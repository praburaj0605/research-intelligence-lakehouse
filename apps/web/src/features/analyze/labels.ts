import type { StatsAnalysis } from "../../api/schemas";

/** What people read for each analysis, here and wherever an analysis is shown. */
export const ANALYSIS_LABEL: Record<StatsAnalysis, string> = {
  describe: "Describe the data",
  correlation: "Correlation between two variables",
  ttest: "Compare means (t-test)",
  anova: "Compare several groups (ANOVA)",
  chisquare: "Association between categories (chi-square)",
  regression: "Linear regression",
};

/** The label for an analysis name that may come from a model or an older run. */
export const analysisLabel = (name: string): string =>
  Object.hasOwn(ANALYSIS_LABEL, name) ? ANALYSIS_LABEL[name as StatsAnalysis] : name;
