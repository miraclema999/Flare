using System;
using System.Drawing;
using System.Globalization;
using System.Text;
using Grasshopper.Kernel;
using Rhino.Geometry;

namespace FlareSolver
{
    /// <summary>
    /// Maps a point to the closest detection point of a stored run, so the
    /// detector-index readers (Minute Series / Face Luminance / Face Glare /
    /// HOY detail) can be wired without counting list positions.
    /// </summary>
    public class FlareNearestDetectorComponent : GH_Component
    {
        private const int InRunId = 0;
        private const int InPoint = 1;

        private const int OutDetector = 0;
        private const int OutDistance = 1;
        private const int OutPoint = 2;
        private const int OutReport = 3;

        private NearestOutput _cached;

        public FlareNearestDetectorComponent()
            : base("Flare Nearest Detector", "FlareNearest",
                   "Finds the closest detection point of a run and returns its index " +
                   "for the detector_ inputs.",
                   "Flare", "Results")
        {
        }

        public override Guid ComponentGuid => new Guid("4c3f8d55-ae6b-4f50-9d24-9a7c5e0b3d64");

        public override GH_Exposure Exposure => GH_Exposure.secondary;

        protected override Bitmap Icon => FlareIcons.Nearest;

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
            pManager.AddTextParameter("_run_id", "R", "Solver run_id (FLR-...).",
                GH_ParamAccess.item);
            pManager.AddPointParameter("_point", "P",
                "Query point (e.g. a viewpoint); the nearest detection point is returned.",
                GH_ParamAccess.item);
            for (var index = 0; index < 2; index++)
            {
                pManager[index].Optional = true;
            }
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddIntegerParameter("detector_", "D",
                "Index of the nearest detection point (0-based).", GH_ParamAccess.item);
            pManager.AddNumberParameter("distance", "Dist",
                "Distance from _point to that detection point (model units).",
                GH_ParamAccess.item);
            pManager.AddPointParameter("point", "Pt",
                "Position of the nearest detection point.", GH_ParamAccess.item);
            pManager.AddTextParameter("report", "Rp", "", GH_ParamAccess.item);
            FlarePins.UseFullNames(this);
        }

        protected override void SolveInstance(IGH_DataAccess DA)
        {
            var runId = string.Empty;
            var point = Point3d.Unset;
            DA.GetData(InRunId, ref runId);
            DA.GetData(InPoint, ref point);
            if (string.IsNullOrEmpty(runId))
            {
                PublishEmpty(DA, "Connect _run_id (the Solver's run_id).");
                return;
            }
            if (!point.IsValid)
            {
                PublishEmpty(DA, "Connect _point (a query location).");
                return;
            }
            var key = runId + "|" + point.ToString();
            if (_cached != null && _cached.Key == key)
            {
                Publish(DA, _cached);
                return;
            }
            try
            {
                var result = FlareResultStore.Get(runId);
                if (result == null)
                {
                    throw new InvalidOperationException(string.Format(
                        "Unknown run_id '{0}'. The session store keeps the last 8 " +
                        "results; rerun the Solver if it was evicted.", runId));
                }
                var points = result.Points;
                if (points == null || points.Length == 0)
                {
                    throw new InvalidOperationException("This run has no detection points.");
                }
                var best = 0;
                var bestDistance = double.MaxValue;
                for (var index = 0; index < points.Length; index++)
                {
                    var dx = points[index].X - point.X;
                    var dy = points[index].Y - point.Y;
                    var dz = points[index].Z - point.Z;
                    var square = dx * dx + dy * dy + dz * dz;
                    if (square < bestDistance)
                    {
                        bestDistance = square;
                        best = index;
                    }
                }
                var output = new NearestOutput
                {
                    Key = key,
                    RunId = result.RunId,
                    Index = best,
                    Distance = Math.Sqrt(bestDistance),
                    Point = points[best],
                    Count = points.Length,
                    TargetId = result.TargetIds != null
                        && best < result.TargetIds.Length
                        ? result.TargetIds[best] : string.Empty,
                };
                output.Build();
                _cached = output;
                Publish(DA, output);
            }
            catch (Exception error)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error,
                    error is FlareException ? error.Message : error.ToString());
                PublishEmpty(DA, "ERROR: " + error.Message);
            }
        }

        private static void Publish(IGH_DataAccess DA, NearestOutput output)
        {
            DA.SetData(OutDetector, output.Index);
            DA.SetData(OutDistance, output.Distance);
            DA.SetData(OutPoint, output.Point);
            DA.SetData(OutReport, output.Report);
        }

        private void PublishEmpty(IGH_DataAccess DA, string report)
        {
            _cached = null;
            DA.SetData(OutDetector, -1);
            DA.SetData(OutDistance, 0.0);
            DA.SetData(OutPoint, Point3d.Unset);
            DA.SetData(OutReport, report);
        }
    }

    internal sealed class NearestOutput
    {
        internal string Key = string.Empty;
        internal string RunId = string.Empty;
        internal int Index;
        internal double Distance;
        internal Point3d Point;
        internal int Count;
        internal string TargetId = string.Empty;
        internal string Report = string.Empty;

        internal void Build()
        {
            var report = new StringBuilder();
            report.AppendLine("Flare Nearest Detector 1.12.6");
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Run: {0}; detector {1} of {2} (target '{3}'); distance {4:G6}",
                RunId, Index, Count, TargetId, Distance).AppendLine();
            report.AppendFormat(CultureInfo.InvariantCulture,
                "Position: {0:F6}, {1:F6}, {2:F6}. Feed detector_ with {3}.",
                Point.X, Point.Y, Point.Z, Index).AppendLine();
            report.Append(FlareResultStore.Describe());
            Report = report.ToString().TrimEnd();
        }
    }
}
