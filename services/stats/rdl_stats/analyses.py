"""The allow-listed analyses. Each takes (frame, params, rng) and returns a result dict.

Common result shape (doc 03 "Statistical result" evidence):
    analysis, method, n, statistic {name, value, df}, p_value,
    effect_size {name, value, ci, interpretation}, assumptions [...],
    alternatives [...], warnings [...], tables [...], figures [...], summary
"""

from __future__ import annotations

import math
from typing import Any, Callable

import numpy as np
import pandas as pd
from scipy import stats
import statsmodels.api as sm
from statsmodels.stats.diagnostic import het_breuschpagan
from statsmodels.stats.oneway import anova_oneway
from statsmodels.stats.outliers_influence import variance_inflation_factor
from statsmodels.stats.stattools import durbin_watson, jarque_bera

ALPHA = 0.05
SHAPIRO_MAX = 5000
FIGURE_POINTS = 2000
MAX_LEVELS = 50


class AnalysisError(Exception):
    """A problem with the request or the data, reported to the researcher."""

    def __init__(self, code: str, message: str):
        super().__init__(message)
        self.code = code
        self.message = message


def invalid(msg: str) -> AnalysisError:
    return AnalysisError("invalid_params", msg)


def insufficient(msg: str) -> AnalysisError:
    return AnalysisError("insufficient_data", msg)


# ---------------------------------------------------------------- helpers


def _col(df: pd.DataFrame, name: Any) -> str:
    if not isinstance(name, str) or name not in df.columns:
        raise invalid(f"Column {name!r} is not in the input.")
    return name


def _numeric(df: pd.DataFrame, name: Any) -> pd.Series:
    c = _col(df, name)
    s = df[c]
    if pd.api.types.is_bool_dtype(s):
        return s.astype("float64")
    if not pd.api.types.is_numeric_dtype(s):
        conv = pd.to_numeric(s, errors="coerce")
        if conv.notna().sum() == 0 or conv.isna().sum() > s.isna().sum():
            raise invalid(f"Column {c!r} is not numeric.")
        s = conv
    return s.astype("float64")


def _levels(s: pd.Series) -> list[Any]:
    lv = sorted(s.dropna().unique().tolist(), key=lambda v: (str(type(v)), v))
    if len(lv) > MAX_LEVELS:
        raise invalid(f"Column {s.name!r} has {len(lv)} distinct values; at most {MAX_LEVELS} groups are supported.")
    return lv


def _f(x: Any) -> float | None:
    """JSON-safe float rounded to 12 significant digits (stable output hashes)."""
    if x is None:
        return None
    try:
        v = float(x)
    except (TypeError, ValueError):
        return None
    if not math.isfinite(v):
        return None
    return float(f"{v:.12g}")


def _label(v: Any) -> Any:
    if isinstance(v, (np.integer,)):
        return int(v)
    if isinstance(v, (np.floating,)):
        return _f(v)
    if isinstance(v, (int, float, str, bool)) or v is None:
        return v
    return str(v)


def _shapiro(x: np.ndarray, name: str) -> dict:
    n = len(x)
    if n < 3:
        return {"name": f"Normality of {name}", "test": "Shapiro-Wilk", "statistic": None, "p_value": None, "passed": None,
                "note": "Too few values to test (need at least 3)."}
    if n > SHAPIRO_MAX:
        return {"name": f"Normality of {name}", "test": "Shapiro-Wilk", "statistic": None, "p_value": None, "passed": None,
                "note": f"Not tested: n = {n} is large; with large samples the test is not informative and the mean is approximately normal."}
    if np.ptp(x) == 0:
        return {"name": f"Normality of {name}", "test": "Shapiro-Wilk", "statistic": None, "p_value": None, "passed": False,
                "note": "All values are equal."}
    w, p = stats.shapiro(x)
    return {"name": f"Normality of {name}", "test": "Shapiro-Wilk", "statistic": _f(w), "p_value": _f(p), "passed": bool(p >= ALPHA),
            "note": None if p >= ALPHA else "Evidence of non-normality at the 5% level."}


def _sample_idx(n: int, rng: np.random.Generator) -> np.ndarray:
    if n <= FIGURE_POINTS:
        return np.arange(n)
    return np.sort(rng.choice(n, FIGURE_POINTS, replace=False))


def _ci_mean(x: np.ndarray, level: float = 0.95) -> list[float | None]:
    n = len(x)
    if n < 2:
        return [None, None]
    m, se = x.mean(), x.std(ddof=1) / math.sqrt(n)
    t = stats.t.ppf(0.5 + level / 2, n - 1)
    return [_f(m - t * se), _f(m + t * se)]


def _magnitude(name: str, v: float | None) -> str | None:
    if v is None:
        return None
    a = abs(v)
    cuts = {
        "hedges_g": (0.2, 0.5, 0.8),
        "cohens_dz": (0.2, 0.5, 0.8),
        "r": (0.1, 0.3, 0.5),
        "cramers_v": (0.1, 0.3, 0.5),
        "eta_squared": (0.01, 0.06, 0.14),
    }.get(name)
    if cuts is None:
        return None
    words = ("negligible", "small", "medium", "large")
    return words[sum(a >= c for c in cuts)] + " (conventional thresholds)"


def _fmt_p(p: float | None) -> str:
    if p is None:
        return "p unavailable"
    return "p < 0.001" if p < 0.001 else f"p = {p:.3f}"


def _hist(x: np.ndarray) -> dict:
    if len(x) == 0:
        return {"edges": [], "counts": []}
    bins = np.histogram_bin_edges(x, bins="fd") if np.ptp(x) > 0 else np.array([x[0] - 0.5, x[0] + 0.5])
    if len(bins) > 31:
        bins = np.linspace(x.min(), x.max(), 31)
    counts, edges = np.histogram(x, bins=bins)
    return {"edges": [_f(e) for e in edges], "counts": [int(c) for c in counts]}


def _base(analysis: str, method: str, n: int) -> dict:
    return {"analysis": analysis, "method": method, "n": int(n), "statistic": None, "p_value": None, "effect_size": None,
            "assumptions": [], "alternatives": [], "warnings": [], "tables": [], "figures": [], "summary": ""}


# ---------------------------------------------------------------- US-8.1


def describe(df: pd.DataFrame, params: dict, rng: np.random.Generator) -> dict:
    cols = params.get("columns") or list(df.columns)
    if not isinstance(cols, list) or not cols:
        raise invalid("columns must be a non-empty list.")
    cols = [_col(df, c) for c in cols]
    num_rows, cat_rows, figures = [], [], []
    for c in cols:
        s = df[c]
        missing = int(s.isna().sum())
        if pd.api.types.is_numeric_dtype(s) and not pd.api.types.is_bool_dtype(s):
            x = s.dropna().to_numpy(dtype="float64")
            n = len(x)
            q = np.quantile(x, [0.25, 0.5, 0.75]) if n else [None] * 3
            num_rows.append([
                c, n, missing,
                _f(x.mean()) if n else None,
                _f(x.std(ddof=1)) if n > 1 else None,
                _f(x.min()) if n else None, _f(q[0]), _f(q[1]), _f(q[2]),
                _f(x.max()) if n else None,
                _f(stats.skew(x, bias=False)) if n > 2 and np.ptp(x) > 0 else None,
                _f(stats.kurtosis(x, bias=False)) if n > 3 and np.ptp(x) > 0 else None,
                *_ci_mean(x),
            ])
            figures.append({"kind": "histogram", "title": f"Distribution of {c}", "column": c, "data": _hist(x)})
        else:
            vc = s.dropna().astype(str).value_counts()
            vc = vc.sort_values(ascending=False, kind="stable")
            top = [[str(k), int(v)] for k, v in sorted(vc.items(), key=lambda kv: (-kv[1], kv[0]))[:20]]
            cat_rows.append([c, int(s.notna().sum()), missing, int(len(vc)),
                             "; ".join(f"{k} ({v})" for k, v in top[:5])])
            figures.append({"kind": "bar", "title": f"Most frequent values of {c}", "column": c,
                            "data": {"labels": [t[0] for t in top], "counts": [t[1] for t in top]}})
    r = _base("describe", "Descriptive statistics", len(df))
    if num_rows:
        r["tables"].append({"name": "Numeric columns",
                            "columns": ["column", "n", "missing", "mean", "sd", "min", "q1", "median", "q3", "max",
                                        "skewness", "excess_kurtosis", "mean_ci95_low", "mean_ci95_high"],
                            "rows": num_rows})
    if cat_rows:
        r["tables"].append({"name": "Categorical columns", "columns": ["column", "n", "missing", "distinct", "most_frequent"],
                            "rows": cat_rows})
    r["figures"] = figures
    for row in num_rows:
        if row[2] > 0:
            r["warnings"].append(f"{row[0]}: {row[2]} missing value(s) excluded.")
    r["summary"] = f"Summarised {len(cols)} column(s) over {len(df)} row(s)."
    return r


# ---------------------------------------------------------------- US-8.2


def correlation(df: pd.DataFrame, params: dict, rng: np.random.Generator) -> dict:
    xc, yc = _col(df, params.get("x")), _col(df, params.get("y"))
    if xc == yc:
        raise invalid("x and y must be different columns.")
    method = params.get("method", "auto")
    if method not in ("auto", "pearson", "spearman", "kendall"):
        raise invalid("method must be auto, pearson, spearman or kendall.")
    pair = pd.DataFrame({"x": _numeric(df, xc), "y": _numeric(df, yc)}).dropna()
    n = len(pair)
    if n < 3:
        raise insufficient(f"Only {n} complete pair(s); at least 3 are needed.")
    x, y = pair["x"].to_numpy(), pair["y"].to_numpy()
    if np.ptp(x) == 0 or np.ptp(y) == 0:
        raise insufficient("One of the columns has no variation; correlation is undefined.")
    norm = [_shapiro(x, xc), _shapiro(y, yc)]
    reason = None
    if method == "auto":
        if any(a["passed"] is False for a in norm):
            method, reason = "spearman", "Spearman chosen: at least one variable departs from normality."
        else:
            method, reason = "pearson", "Pearson chosen: no evidence against normality of either variable."
    if method == "pearson":
        res = stats.pearsonr(x, y)
        r_, p = float(res.statistic), float(res.pvalue)
        ci = res.confidence_interval(0.95)
        ci = [_f(ci.low), _f(ci.high)]
        name = "Pearson correlation"
    elif method == "spearman":
        res = stats.spearmanr(x, y)
        r_, p = float(res.statistic), float(res.pvalue)
        if n > 3 and abs(r_) < 1:
            z, se = math.atanh(r_), 1.06 / math.sqrt(n - 3)  # Fieller et al. (1957) approximation
            ci = [_f(math.tanh(z - 1.96 * se)), _f(math.tanh(z + 1.96 * se))]
        else:
            ci = [None, None]
        name = "Spearman rank correlation"
    else:
        res = stats.kendalltau(x, y)
        r_, p, ci = float(res.statistic), float(res.pvalue), [None, None]
        name = "Kendall rank correlation (tau-b)"
    r = _base("correlation", name, n)
    r["statistic"] = {"name": {"pearson": "r", "spearman": "rho", "kendall": "tau"}[method], "value": _f(r_), "df": n - 2 if method == "pearson" else None}
    r["p_value"] = _f(p)
    r["effect_size"] = {"name": "r", "value": _f(r_), "ci": ci, "interpretation": _magnitude("r", r_)}
    r["assumptions"] = norm if method == "pearson" else []
    if method != "pearson":
        r["assumptions"].append({"name": "Monotonic relationship", "test": None, "statistic": None, "p_value": None, "passed": None,
                                 "note": "Rank correlation measures monotonic, not only linear, association; check the scatter plot."})
    zx, zy = np.abs(stats.zscore(x)), np.abs(stats.zscore(y))
    outliers = int(((zx > 3) | (zy > 3)).sum())
    if reason:
        r["warnings"].append(reason)
    dropped = len(df) - n
    if dropped:
        r["warnings"].append(f"{dropped} row(s) with a missing value excluded.")
    if outliers:
        r["warnings"].append(f"{outliers} point(s) lie more than 3 SD from a mean and may drive the result.")
    if n < 30:
        r["warnings"].append(f"Small sample (n = {n}); the estimate is imprecise.")
    r["warnings"].append("Correlation does not imply causation.")
    idx = _sample_idx(n, rng)
    r["figures"].append({"kind": "scatter", "title": f"{yc} against {xc}", "x": xc, "y": yc,
                         "data": {"x": [_f(v) for v in x[idx]], "y": [_f(v) for v in y[idx]], "sampled": bool(len(idx) < n)}})
    r["summary"] = f"{name} between {xc} and {yc}: {r['statistic']['name']} = {r_:.3f}, {_fmt_p(p)}, n = {n}."
    return r


# ---------------------------------------------------------------- US-8.3


def _hedges_g(a: np.ndarray, b: np.ndarray) -> tuple[float, list[float | None]]:
    n1, n2 = len(a), len(b)
    sp = math.sqrt(((n1 - 1) * a.var(ddof=1) + (n2 - 1) * b.var(ddof=1)) / (n1 + n2 - 2))
    d = (a.mean() - b.mean()) / sp if sp > 0 else float("nan")
    j = 1 - 3 / (4 * (n1 + n2) - 9)
    g = d * j
    se = math.sqrt((n1 + n2) / (n1 * n2) + g * g / (2 * (n1 + n2)))
    return g, [_f(g - 1.96 * se), _f(g + 1.96 * se)]


def ttest(df: pd.DataFrame, params: dict, rng: np.random.Generator) -> dict:
    kind = params.get("kind", "two_sample")
    if kind == "two_sample":
        vc, gc = _col(df, params.get("value")), _col(df, params.get("group"))
        frame = pd.DataFrame({"v": _numeric(df, vc), "g": df[gc]}).dropna()
        levels = params.get("groups") or _levels(frame["g"])
        if len(levels) != 2:
            raise invalid(f"Column {gc!r} must have exactly two groups (found {len(levels)}); choose two with 'groups'.")
        a = frame.loc[frame["g"] == levels[0], "v"].to_numpy()
        b = frame.loc[frame["g"] == levels[1], "v"].to_numpy()
        if len(a) < 2 or len(b) < 2:
            raise insufficient("Each group needs at least 2 values.")
        equal_var = bool(params.get("equal_var", False))
        res = stats.ttest_ind(a, b, equal_var=equal_var)
        ci = res.confidence_interval(0.95)
        name = "Student's two-sample t-test" if equal_var else "Welch's two-sample t-test"
        r = _base("ttest", name, len(a) + len(b))
        r["statistic"] = {"name": "t", "value": _f(res.statistic), "df": _f(res.df)}
        r["p_value"] = _f(res.pvalue)
        g, gci = _hedges_g(a, b)
        r["effect_size"] = {"name": "hedges_g", "value": _f(g), "ci": gci, "interpretation": _magnitude("hedges_g", g)}
        r["ci"] = {"name": f"Mean difference ({levels[0]} − {levels[1]})", "estimate": _f(a.mean() - b.mean()), "level": 0.95,
                   "low": _f(ci.low), "high": _f(ci.high)}
        r["assumptions"] = [_shapiro(a, f"{vc} in {levels[0]}"), _shapiro(b, f"{vc} in {levels[1]}")]
        lev = stats.levene(a, b, center="median")
        r["assumptions"].append({"name": "Equal variances", "test": "Levene (median)", "statistic": _f(lev.statistic),
                                 "p_value": _f(lev.pvalue), "passed": bool(lev.pvalue >= ALPHA),
                                 "note": "Welch's test does not assume equal variances." if not equal_var else None})
        if equal_var and lev.pvalue < ALPHA:
            r["warnings"].append("Variances differ; Welch's test (equal_var = false) is more reliable here.")
        mw = stats.mannwhitneyu(a, b, alternative="two-sided")
        r["alternatives"].append({"method": "Mann-Whitney U", "statistic": {"name": "U", "value": _f(mw.statistic)}, "p_value": _f(mw.pvalue)})
        r["tables"].append({"name": "Groups", "columns": ["group", "n", "mean", "sd", "median"],
                            "rows": [[_label(levels[i]), len(s), _f(s.mean()), _f(s.std(ddof=1)), _f(np.median(s))] for i, s in enumerate((a, b))]})
        r["figures"].append({"kind": "box", "title": f"{vc} by {gc}", "data": _boxes([(levels[0], a), (levels[1], b)])})
        subject = f"{vc} between {levels[0]} and {levels[1]}"
    elif kind == "paired":
        xc, yc = _col(df, params.get("x")), _col(df, params.get("y"))
        frame = pd.DataFrame({"x": _numeric(df, xc), "y": _numeric(df, yc)}).dropna()
        if len(frame) < 2:
            raise insufficient("At least 2 complete pairs are needed.")
        d = (frame["x"] - frame["y"]).to_numpy()
        res = stats.ttest_rel(frame["x"], frame["y"])
        ci = res.confidence_interval(0.95)
        r = _base("ttest", "Paired t-test", len(d))
        r["statistic"] = {"name": "t", "value": _f(res.statistic), "df": _f(res.df)}
        r["p_value"] = _f(res.pvalue)
        sd = d.std(ddof=1)
        dz = d.mean() / sd if sd > 0 else float("nan")
        r["effect_size"] = {"name": "cohens_dz", "value": _f(dz), "ci": None, "interpretation": _magnitude("cohens_dz", dz)}
        r["ci"] = {"name": f"Mean difference ({xc} − {yc})", "estimate": _f(d.mean()), "level": 0.95, "low": _f(ci.low), "high": _f(ci.high)}
        r["assumptions"] = [_shapiro(d, "the differences")]
        if np.any(d != 0):
            w = stats.wilcoxon(frame["x"], frame["y"])
            r["alternatives"].append({"method": "Wilcoxon signed-rank", "statistic": {"name": "W", "value": _f(w.statistic)}, "p_value": _f(w.pvalue)})
        subject = f"{xc} and {yc} (paired)"
    elif kind == "one_sample":
        xc = _col(df, params.get("x"))
        mu = params.get("mu", 0)
        if not isinstance(mu, (int, float)) or isinstance(mu, bool):
            raise invalid("mu must be a number.")
        x = _numeric(df, xc).dropna().to_numpy()
        if len(x) < 2:
            raise insufficient("At least 2 values are needed.")
        res = stats.ttest_1samp(x, mu)
        ci = res.confidence_interval(0.95)
        r = _base("ttest", "One-sample t-test", len(x))
        r["statistic"] = {"name": "t", "value": _f(res.statistic), "df": _f(res.df)}
        r["p_value"] = _f(res.pvalue)
        sd = x.std(ddof=1)
        d = (x.mean() - mu) / sd if sd > 0 else float("nan")
        r["effect_size"] = {"name": "cohens_dz", "value": _f(d), "ci": None, "interpretation": _magnitude("cohens_dz", d)}
        r["ci"] = {"name": f"Mean of {xc}", "estimate": _f(x.mean()), "level": 0.95, "low": _f(ci.low), "high": _f(ci.high)}
        r["assumptions"] = [_shapiro(x, xc)]
        if np.any(x != mu):
            w = stats.wilcoxon(x - mu)
            r["alternatives"].append({"method": "Wilcoxon signed-rank", "statistic": {"name": "W", "value": _f(w.statistic)}, "p_value": _f(w.pvalue)})
        subject = f"mean of {xc} against {mu}"
    else:
        raise invalid("kind must be two_sample, paired or one_sample.")
    if any(a["passed"] is False for a in r["assumptions"] if a["name"].startswith("Normality")) and r["n"] < 30:
        r["warnings"].append("Normality is doubtful with a small sample; prefer the rank-based alternative.")
    r["summary"] = f"{r['method']} of {subject}: t = {r['statistic']['value']:.3f}, {_fmt_p(r['p_value'])}, n = {r['n']}."
    return r


def _boxes(groups: list[tuple[Any, np.ndarray]]) -> list[dict]:
    out = []
    for label, x in groups:
        q1, med, q3 = np.quantile(x, [0.25, 0.5, 0.75])
        iqr = q3 - q1
        lo, hi = x[x >= q1 - 1.5 * iqr].min(), x[x <= q3 + 1.5 * iqr].max()
        out.append({"label": _label(label), "n": int(len(x)), "q1": _f(q1), "median": _f(med), "q3": _f(q3),
                    "whisker_low": _f(lo), "whisker_high": _f(hi)})
    return out


def chisquare(df: pd.DataFrame, params: dict, rng: np.random.Generator) -> dict:
    rc, cc = _col(df, params.get("row")), _col(df, params.get("col"))
    if rc == cc:
        raise invalid("row and col must be different columns.")
    frame = df[[rc, cc]].dropna()
    rl, cl = _levels(frame[rc]), _levels(frame[cc])
    if len(rl) < 2 or len(cl) < 2:
        raise insufficient("Each variable needs at least two categories.")
    table = pd.crosstab(frame[rc], frame[cc]).reindex(index=rl, columns=cl, fill_value=0)
    obs = table.to_numpy()
    n = int(obs.sum())
    chi2, p, dof, expected = stats.chi2_contingency(obs, correction=False)
    r = _base("chisquare", "Pearson's chi-square test of independence", n)
    r["statistic"] = {"name": "chi2", "value": _f(chi2), "df": int(dof)}
    r["p_value"] = _f(p)
    v = math.sqrt(chi2 / (n * (min(obs.shape) - 1)))
    r["effect_size"] = {"name": "cramers_v", "value": _f(v), "ci": None, "interpretation": _magnitude("cramers_v", v)}
    low = int((expected < 5).sum())
    share = low / expected.size
    ok = bool(share <= 0.2 and expected.min() >= 1)
    r["assumptions"].append({"name": "Expected counts", "test": "Cochran's rule", "statistic": _f(expected.min()), "p_value": None, "passed": ok,
                             "note": f"{low} of {expected.size} cells have expected count < 5 (minimum {expected.min():.2f})."})
    if obs.shape == (2, 2):
        fe = stats.fisher_exact(obs)
        r["alternatives"].append({"method": "Fisher's exact test", "statistic": {"name": "odds_ratio", "value": _f(fe.statistic)}, "p_value": _f(fe.pvalue)})
        y = stats.chi2_contingency(obs, correction=True)
        r["alternatives"].append({"method": "Chi-square with Yates continuity correction", "statistic": {"name": "chi2", "value": _f(y[0])}, "p_value": _f(y[1])})
    if not ok:
        r["warnings"].append("Expected counts are too small for the chi-square approximation"
                             + ("; use Fisher's exact test." if obs.shape == (2, 2) else "; consider merging categories."))
    r["tables"].append({"name": "Observed counts", "columns": [rc] + [str(_label(c)) for c in cl],
                        "rows": [[_label(rl[i])] + [int(v) for v in obs[i]] for i in range(len(rl))]})
    r["tables"].append({"name": "Expected counts", "columns": [rc] + [str(_label(c)) for c in cl],
                        "rows": [[_label(rl[i])] + [_f(v) for v in expected[i]] for i in range(len(rl))]})
    r["summary"] = f"Chi-square test of {rc} by {cc}: χ²({dof}) = {chi2:.3f}, {_fmt_p(p)}, n = {n}, Cramér's V = {v:.3f}."
    return r


def anova(df: pd.DataFrame, params: dict, rng: np.random.Generator) -> dict:
    vc, gc = _col(df, params.get("value")), _col(df, params.get("group"))
    frame = pd.DataFrame({"v": _numeric(df, vc), "g": df[gc]}).dropna()
    levels = _levels(frame["g"])
    if len(levels) < 2:
        raise insufficient("At least two groups are needed.")
    groups = [frame.loc[frame["g"] == lv, "v"].to_numpy() for lv in levels]
    if any(len(g) < 2 for g in groups):
        raise insufficient("Each group needs at least 2 values.")
    f, p = stats.f_oneway(*groups)
    n, k = len(frame), len(groups)
    grand = frame["v"].mean()
    ss_between = sum(len(g) * (g.mean() - grand) ** 2 for g in groups)
    ss_within = sum(((g - g.mean()) ** 2).sum() for g in groups)
    ss_total = ss_between + ss_within
    ms_within = ss_within / (n - k)
    eta2 = ss_between / ss_total if ss_total > 0 else float("nan")
    omega2 = (ss_between - (k - 1) * ms_within) / (ss_total + ms_within) if ss_total > 0 else float("nan")
    r = _base("anova", "One-way ANOVA", n)
    r["statistic"] = {"name": "F", "value": _f(f), "df": [k - 1, n - k]}
    r["p_value"] = _f(p)
    r["effect_size"] = {"name": "eta_squared", "value": _f(eta2), "ci": None, "interpretation": _magnitude("eta_squared", eta2),
                        "omega_squared": _f(omega2)}
    resid = np.concatenate([g - g.mean() for g in groups])
    r["assumptions"].append(_shapiro(resid, "the residuals"))
    lev = stats.levene(*groups, center="median")
    r["assumptions"].append({"name": "Equal variances", "test": "Levene (median)", "statistic": _f(lev.statistic), "p_value": _f(lev.pvalue),
                             "passed": bool(lev.pvalue >= ALPHA), "note": None if lev.pvalue >= ALPHA else "Prefer Welch's ANOVA."})
    w = anova_oneway([g for g in groups], use_var="unequal")
    r["alternatives"].append({"method": "Welch's ANOVA", "statistic": {"name": "F", "value": _f(w.statistic)}, "p_value": _f(w.pvalue)})
    kw = stats.kruskal(*groups)
    r["alternatives"].append({"method": "Kruskal-Wallis", "statistic": {"name": "H", "value": _f(kw.statistic)}, "p_value": _f(kw.pvalue)})
    r["tables"].append({"name": "Groups", "columns": ["group", "n", "mean", "sd", "median"],
                        "rows": [[_label(levels[i]), len(g), _f(g.mean()), _f(g.std(ddof=1)), _f(np.median(g))] for i, g in enumerate(groups)]})
    r["tables"].append({"name": "ANOVA table", "columns": ["source", "sum_sq", "df", "mean_sq", "F", "p"],
                        "rows": [["between groups", _f(ss_between), k - 1, _f(ss_between / (k - 1)), _f(f), _f(p)],
                                 ["within groups", _f(ss_within), n - k, _f(ms_within), None, None]]})
    if k > 2:
        th = stats.tukey_hsd(*groups)
        ci = th.confidence_interval(0.95)
        rows = []
        for i in range(k):
            for j in range(i + 1, k):
                rows.append([_label(levels[i]), _label(levels[j]), _f(groups[i].mean() - groups[j].mean()),
                             _f(ci.low[i, j]), _f(ci.high[i, j]), _f(th.pvalue[i, j])])
        r["tables"].append({"name": "Tukey HSD pairwise comparisons", "columns": ["group_a", "group_b", "mean_diff", "ci95_low", "ci95_high", "p_adj"], "rows": rows})
    if lev.pvalue < ALPHA:
        r["warnings"].append("Variances differ between groups; report Welch's ANOVA.")
    r["figures"].append({"kind": "box", "title": f"{vc} by {gc}", "data": _boxes(list(zip(levels, groups)))})
    r["summary"] = f"One-way ANOVA of {vc} across {k} groups of {gc}: F({k - 1}, {n - k}) = {f:.3f}, {_fmt_p(p)}, η² = {eta2:.3f}."
    return r


# ---------------------------------------------------------------- US-8.4


def regression(df: pd.DataFrame, params: dict, rng: np.random.Generator) -> dict:
    yc = _col(df, params.get("outcome"))
    preds = params.get("predictors")
    if not isinstance(preds, list) or not preds:
        raise invalid("predictors must be a non-empty list of columns.")
    preds = [_col(df, p) for p in preds]
    if yc in preds or len(set(preds)) != len(preds):
        raise invalid("predictors must be distinct and must not include the outcome.")
    cats = params.get("categorical") or []
    if not isinstance(cats, list) or any(c not in preds for c in cats):
        raise invalid("categorical must list predictors.")
    frame = pd.DataFrame({yc: _numeric(df, yc)})
    for p in preds:
        is_cat = p in cats or not (pd.api.types.is_numeric_dtype(df[p]) or pd.api.types.is_bool_dtype(df[p]))
        frame[p] = df[p] if is_cat else _numeric(df, p)
        if is_cat and p not in cats:
            cats = cats + [p]
    frame = frame.dropna()
    dropped = len(df) - len(frame)
    parts, terms = [], []
    for p in preds:
        if p in cats:
            lv = _levels(frame[p])
            if len(lv) < 2:
                raise insufficient(f"Predictor {p!r} has only one category in the complete rows.")
            for level in lv[1:]:
                parts.append((frame[p] == level).astype("float64").rename(f"{p}[{level}]"))
                terms.append(f"{p}[{level}]")
        else:
            parts.append(frame[p].rename(p))
            terms.append(p)
    X = pd.concat(parts, axis=1)
    X.insert(0, "(intercept)", 1.0)
    y = frame[yc]
    n, kx = X.shape
    if n <= kx:
        raise insufficient(f"{n} complete row(s) for {kx} coefficient(s); more data is needed.")
    if np.linalg.matrix_rank(X.to_numpy()) < kx:
        raise invalid("Predictors are perfectly collinear; remove a redundant predictor.")
    fit = sm.OLS(y, X).fit()
    ci = fit.conf_int(0.05)
    r = _base("regression", "Ordinary least squares regression", n)
    r["statistic"] = {"name": "F", "value": _f(fit.fvalue), "df": [int(fit.df_model), int(fit.df_resid)]}
    r["p_value"] = _f(fit.f_pvalue)
    r["effect_size"] = {"name": "r_squared", "value": _f(fit.rsquared), "ci": None, "interpretation": None, "adj_r_squared": _f(fit.rsquared_adj)}
    r["tables"].append({"name": "Coefficients", "columns": ["term", "estimate", "std_error", "t", "p", "ci95_low", "ci95_high"],
                        "rows": [[t, _f(fit.params[t]), _f(fit.bse[t]), _f(fit.tvalues[t]), _f(fit.pvalues[t]), _f(ci.loc[t, 0]), _f(ci.loc[t, 1])]
                                 for t in X.columns]})
    r["tables"].append({"name": "Model fit", "columns": ["statistic", "value"],
                        "rows": [["n", n], ["r_squared", _f(fit.rsquared)], ["adj_r_squared", _f(fit.rsquared_adj)],
                                 ["F", _f(fit.fvalue)], ["F_p", _f(fit.f_pvalue)], ["AIC", _f(fit.aic)], ["BIC", _f(fit.bic)],
                                 ["residual_std_error", _f(math.sqrt(fit.scale))]]})
    resid, fitted = fit.resid.to_numpy(), fit.fittedvalues.to_numpy()
    r["assumptions"].append(_shapiro(resid, "the residuals") if n <= SHAPIRO_MAX else
                            {"name": "Normality of the residuals", "test": "Jarque-Bera", "statistic": _f(jarque_bera(resid)[0]),
                             "p_value": _f(jarque_bera(resid)[1]), "passed": bool(jarque_bera(resid)[1] >= ALPHA), "note": None})
    bp = het_breuschpagan(resid, X)
    r["assumptions"].append({"name": "Constant variance of the residuals", "test": "Breusch-Pagan", "statistic": _f(bp[0]), "p_value": _f(bp[1]),
                             "passed": bool(bp[1] >= ALPHA), "note": None if bp[1] >= ALPHA else "Heteroskedasticity: use the robust (HC3) standard errors."})
    dw = durbin_watson(resid)
    r["assumptions"].append({"name": "Independence of the residuals", "test": "Durbin-Watson", "statistic": _f(dw), "p_value": None,
                             "passed": bool(1.5 <= dw <= 2.5), "note": "Meaningful only if rows have a natural order (e.g. time)."})
    if kx > 2:
        vifs = [[t, _f(variance_inflation_factor(X.to_numpy(), i))] for i, t in enumerate(X.columns) if i > 0]
        worst = max(v for _, v in vifs if v is not None) if vifs else None
        r["assumptions"].append({"name": "No strong multicollinearity", "test": "Variance inflation factor", "statistic": worst, "p_value": None,
                                 "passed": bool(worst is not None and worst < 10), "note": "Largest VIF; values above 10 indicate strong collinearity."})
        r["tables"].append({"name": "Variance inflation factors", "columns": ["term", "vif"], "rows": vifs})
    infl = fit.get_influence().cooks_distance[0]
    high = int((infl > 4 / n).sum())
    if high:
        r["warnings"].append(f"{high} observation(s) have high influence (Cook's distance > 4/n).")
    if bp[1] < ALPHA:
        robust = fit.get_robustcov_results(cov_type="HC3")
        rci = robust.conf_int(0.05)
        r["tables"].append({"name": "Coefficients with robust (HC3) standard errors", "columns": ["term", "estimate", "std_error", "p", "ci95_low", "ci95_high"],
                            "rows": [[t, _f(robust.params[i]), _f(robust.bse[i]), _f(robust.pvalues[i]), _f(rci[i, 0]), _f(rci[i, 1])]
                                     for i, t in enumerate(X.columns)]})
    if dropped:
        r["warnings"].append(f"{dropped} row(s) with a missing value excluded.")
    if n < 10 * (kx - 1):
        r["warnings"].append(f"Few rows per predictor ({n} rows, {kx - 1} terms); estimates may be unstable.")
    r["warnings"].append("Coefficients describe associations; causal interpretation needs a suitable design.")
    idx = _sample_idx(n, rng)
    r["figures"].append({"kind": "scatter", "title": "Residuals against fitted values", "x": "fitted", "y": "residual",
                         "data": {"x": [_f(v) for v in fitted[idx]], "y": [_f(v) for v in resid[idx]], "sampled": bool(len(idx) < n)}})
    r["summary"] = (f"OLS of {yc} on {', '.join(preds)}: R² = {fit.rsquared:.3f}, adjusted R² = {fit.rsquared_adj:.3f}, "
                    f"F({int(fit.df_model)}, {int(fit.df_resid)}) = {fit.fvalue:.3f}, {_fmt_p(fit.f_pvalue)}, n = {n}.")
    return r


ANALYSES: dict[str, Callable[[pd.DataFrame, dict, np.random.Generator], dict]] = {
    "describe": describe,
    "correlation": correlation,
    "ttest": ttest,
    "chisquare": chisquare,
    "anova": anova,
    "regression": regression,
}
