"""Checks against published reference results (R datasets, Anscombe, Fisher)."""

import numpy as np
import pandas as pd
import pytest

from rdl_stats.analyses import AnalysisError, anova, chisquare, correlation, describe, regression, ttest

RNG = np.random.default_rng(0)

# R `sleep`: extra hours of sleep under two drugs, same 10 patients.
SLEEP1 = [0.7, -1.6, -0.2, -1.2, -0.1, 3.4, 3.7, 0.8, 0.0, 2.0]
SLEEP2 = [1.9, 0.8, 1.1, 0.1, -0.1, 4.4, 5.5, 1.6, 4.6, 3.4]
# R `PlantGrowth`.
PLANT = {
    "ctrl": [4.17, 5.58, 5.18, 6.11, 4.50, 4.61, 5.17, 4.53, 5.33, 5.14],
    "trt1": [4.81, 4.17, 4.41, 3.59, 5.87, 3.83, 6.03, 4.89, 4.32, 4.69],
    "trt2": [6.31, 5.12, 5.54, 5.50, 5.37, 5.29, 4.92, 6.15, 5.80, 5.26],
}
# Anscombe's quartet, set I.
AX = [10, 8, 13, 9, 11, 14, 6, 4, 12, 7, 5]
AY = [8.04, 6.95, 7.58, 8.81, 8.33, 9.96, 7.24, 4.26, 10.84, 4.82, 5.68]


def sleep_long():
    return pd.DataFrame({"extra": SLEEP1 + SLEEP2, "group": ["1"] * 10 + ["2"] * 10})


def test_welch_matches_r():
    r = ttest(sleep_long(), {"kind": "two_sample", "value": "extra", "group": "group"}, RNG)
    # R: t.test(extra ~ group, data = sleep): t = -1.8608, df = 17.776, p-value = 0.07939
    assert r["statistic"]["value"] == pytest.approx(-1.8608, abs=1e-4)
    assert r["statistic"]["df"] == pytest.approx(17.776, abs=1e-3)
    assert r["p_value"] == pytest.approx(0.07939, abs=1e-5)
    # 95% CI of the difference: -3.3654832  0.2054832
    assert (r["ci"]["low"], r["ci"]["high"]) == pytest.approx((-3.3654832, 0.2054832), abs=1e-6)
    assert r["alternatives"][0]["method"] == "Mann-Whitney U"
    assert {a["name"] for a in r["assumptions"]} >= {"Equal variances"}


def test_paired_matches_r():
    df = pd.DataFrame({"a": SLEEP1, "b": SLEEP2})
    r = ttest(df, {"kind": "paired", "x": "a", "y": "b"}, RNG)
    # R: t.test(sleep1, sleep2, paired = TRUE): t = -4.0621, df = 9, p-value = 0.002833
    assert r["statistic"]["value"] == pytest.approx(-4.0621, abs=1e-4)
    assert r["statistic"]["df"] == 9
    assert r["p_value"] == pytest.approx(0.002833, abs=1e-6)
    d = np.array(SLEEP1) - np.array(SLEEP2)
    assert r["effect_size"]["value"] == pytest.approx(d.mean() / d.std(ddof=1), rel=1e-9)


def test_one_sample():
    r = ttest(pd.DataFrame({"x": SLEEP1}), {"kind": "one_sample", "x": "x", "mu": 0}, RNG)
    x = np.array(SLEEP1)
    t = x.mean() / (x.std(ddof=1) / np.sqrt(10))
    assert r["statistic"]["value"] == pytest.approx(t, rel=1e-9)


def test_anova_matches_r():
    df = pd.DataFrame({"weight": sum(PLANT.values(), []), "group": [g for g in PLANT for _ in range(10)]})
    r = anova(df, {"value": "weight", "group": "group"}, RNG)
    # R: summary(aov(weight ~ group, PlantGrowth)): F = 4.846 on 2 and 27 df, p = 0.0159; SS 3.766 / 10.492
    assert r["statistic"]["value"] == pytest.approx(4.846, abs=1e-3)
    assert r["statistic"]["df"] == [2, 27]
    assert r["p_value"] == pytest.approx(0.01591, abs=1e-5)
    at = next(t for t in r["tables"] if t["name"] == "ANOVA table")
    assert at["rows"][0][1] == pytest.approx(3.76634, abs=1e-5)
    assert at["rows"][1][1] == pytest.approx(10.49209, abs=1e-5)
    assert r["effect_size"]["value"] == pytest.approx(3.76634 / (3.76634 + 10.49209), abs=1e-5)
    tukey = next(t for t in r["tables"] if t["name"].startswith("Tukey"))
    # R TukeyHSD: trt2-trt1 diff 0.865, p adj 0.0120064
    row = next(x for x in tukey["rows"] if (x[0], x[1]) == ("trt1", "trt2"))
    assert row[2] == pytest.approx(-0.865, abs=1e-9)
    assert row[5] == pytest.approx(0.0120064, abs=1e-5)


def test_correlation_and_regression_match_anscombe():
    df = pd.DataFrame({"x": AX, "y": AY})
    c = correlation(df, {"x": "x", "y": "y", "method": "pearson"}, RNG)
    assert c["statistic"]["value"] == pytest.approx(0.81642, abs=1e-5)
    assert c["statistic"]["value"] == pytest.approx(np.corrcoef(AX, AY)[0, 1], rel=1e-9)
    assert "Correlation does not imply causation." in c["warnings"]
    reg = regression(df, {"outcome": "y", "predictors": ["x"]}, RNG)
    coef = {row[0]: row for row in reg["tables"][0]["rows"]}
    # Anscombe (1973): intercept 3.00, slope 0.500, R² 0.67
    assert coef["(intercept)"][1] == pytest.approx(3.0001, abs=1e-4)
    assert coef["x"][1] == pytest.approx(0.5001, abs=1e-4)
    assert reg["effect_size"]["value"] == pytest.approx(0.66654, abs=1e-5)
    beta = np.linalg.lstsq(np.column_stack([np.ones(11), AX]), AY, rcond=None)[0]
    assert coef["x"][1] == pytest.approx(beta[1], rel=1e-9)


def test_spearman_auto_on_non_normal():
    x = np.exp(np.linspace(0, 6, 60))
    df = pd.DataFrame({"x": x, "y": x**2 + 1})
    r = correlation(df, {"x": "x", "y": "y"}, RNG)
    assert r["method"] == "Spearman rank correlation"
    assert r["statistic"]["value"] == pytest.approx(1.0)


def test_regression_categorical_and_diagnostics():
    rng = np.random.default_rng(1)
    n = 200
    school = np.where(np.arange(n) % 2 == 0, "North", "South")
    hours = rng.uniform(0, 10, n)
    score = 50 + 3 * hours + np.where(school == "South", -5, 0) + rng.normal(0, 2, n)
    df = pd.DataFrame({"score": score, "hours": hours, "school": school})
    r = regression(df, {"outcome": "score", "predictors": ["hours", "school"]}, RNG)
    coef = {row[0]: row for row in r["tables"][0]["rows"]}
    assert coef["hours"][1] == pytest.approx(3, abs=0.1)
    assert coef["school[South]"][1] == pytest.approx(-5, abs=0.6)
    names = {a["name"] for a in r["assumptions"]}
    assert {"Constant variance of the residuals", "No strong multicollinearity"} <= names


def test_fisher_and_chisquare():
    # Fisher's tea tasting: [[3, 1], [1, 3]] → two-sided p = 0.4857
    df = pd.DataFrame({"truth": ["milk"] * 4 + ["tea"] * 4, "guess": ["milk"] * 3 + ["tea"] + ["milk"] + ["tea"] * 3})
    r = chisquare(df, {"row": "truth", "col": "guess"}, RNG)
    fisher = next(a for a in r["alternatives"] if a["method"] == "Fisher's exact test")
    assert fisher["p_value"] == pytest.approx(0.4857, abs=1e-4)
    assert r["assumptions"][0]["passed"] is False
    assert any("Fisher" in w for w in r["warnings"])
    # chi-square by hand: expected 2 everywhere, sum (1²/2)*4 = 2
    assert r["statistic"]["value"] == pytest.approx(2.0)
    assert r["effect_size"]["value"] == pytest.approx(0.5)


def test_describe_and_missing():
    df = pd.DataFrame({"x": [1.0, 2.0, None, 4.0], "c": ["a", "b", "a", None]})
    r = describe(df, {}, RNG)
    num = r["tables"][0]["rows"][0]
    assert num[:4] == ["x", 3, 1, pytest.approx(7 / 3)]
    cat = r["tables"][1]["rows"][0]
    assert cat[:4] == ["c", 3, 1, 2]
    assert any("missing" in w for w in r["warnings"])


@pytest.mark.parametrize(
    "fn,params,code",
    [
        (ttest, {"kind": "two_sample", "value": "nope", "group": "group"}, "invalid_params"),
        (ttest, {"kind": "two_sample", "value": "group", "group": "group"}, "invalid_params"),
        (ttest, {"kind": "zzz"}, "invalid_params"),
        (correlation, {"x": "extra", "y": "extra"}, "invalid_params"),
        (regression, {"outcome": "extra", "predictors": []}, "invalid_params"),
    ],
)
def test_bad_params(fn, params, code):
    df = sleep_long().assign(group=["a"] * 10 + ["b"] * 10)
    with pytest.raises(AnalysisError) as e:
        fn(df, params, RNG)
    assert e.value.code == code


def test_three_groups_rejected_for_ttest():
    df = pd.DataFrame({"v": [1, 2, 3, 4, 5, 6], "g": list("aabbcc")})
    with pytest.raises(AnalysisError, match="exactly two groups"):
        ttest(df, {"value": "v", "group": "g"}, RNG)
