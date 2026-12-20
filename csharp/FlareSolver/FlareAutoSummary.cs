namespace FlareSolver
{
    internal enum AutoSummaryDecision
    {
        None,
        ForcedFull,
        SwitchToSummary,
    }

    /// <summary>
    /// 1.11.0: pure policy for the city-scale auto-Summary switch. Kept apart
    /// from the GH component so the 5,000/5,001 point and 10,000-sample
    /// boundaries can be tested without a Grasshopper document.
    /// </summary>
    internal static class FlareAutoSummary
    {
        internal const int DefaultPointThreshold = 5000;
        internal const long SampleCap = 10000;

        internal static AutoSummaryDecision Decide(
            bool summaryOnly, int points, long catalogSamples,
            int pointThreshold, bool forceFull)
        {
            if (summaryOnly || points == 0)
            {
                return AutoSummaryDecision.None;
            }
            if (points <= pointThreshold)
            {
                return AutoSummaryDecision.None;
            }
            if (catalogSamples <= SampleCap)
            {
                return AutoSummaryDecision.None;
            }
            return forceFull
                ? AutoSummaryDecision.ForcedFull
                : AutoSummaryDecision.SwitchToSummary;
        }
    }
}
