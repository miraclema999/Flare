using System;
using System.Threading;
using Rhino.Geometry;

namespace FlareSolver
{
    /// <summary>
    /// Immutable snapshot handed from the analysis battery to the viewer
    /// batteries through the `visset` port. It carries only what a renderer
    /// needs: the site, the eye, the clipped/coloured fragments and the summary
    /// counts. Meshes, curves and legends are derived by each viewer from this
    /// data, so the two visualizations can use different projections, sizes and
    /// anchors without recomputing the analysis.
    /// </summary>
    public sealed class SkyDiscResult
    {
        private static long _counter;

        internal SolarSkySite Site;
        internal Point3d Eye;
        internal int Projection;
        internal int ColorScheme;
        internal double SceneDiagonal;
        internal SkyFragment[] Fragments = Array.Empty<SkyFragment>();
        /// <summary>
        /// Original face contours (one per visible source face) for the dome
        /// viewer's tracking rays. Rays are sampled from these, so they do not
        /// change when subdiv_deg_ changes.
        /// </summary>
        internal SkySourceFace[] SourceGeometry = Array.Empty<SkySourceFace>();
        /// <summary>True when the CN 0-45 deg window-glare filter was applied.</summary>
        internal bool Deg45Only;
        internal int[] RiskFaces = Array.Empty<int>();
        internal bool HasRisk;
        internal int SourceFaces;
        internal int SourceTriangles;
        internal int LeafTriangles;
        internal int HiddenLeaves;
        internal int InBandFragments;
        internal int SkyGreyFragments;
        internal int BelowFragments;
        internal long Revision;

        internal SkyDiscResult()
        {
            Revision = Interlocked.Increment(ref _counter);
        }

        internal int FragmentCount => Fragments.Length;

        internal string Summary()
        {
            return string.Format(System.Globalization.CultureInfo.InvariantCulture,
                "Reflected sky result #{0}: {1} fragments, {2} risk faces, "
                + "scheme {3}, eye {4:F1},{5:F1},{6:F1}", Revision,
                Fragments.Length, RiskFaces.Length, ColorScheme, Eye.X, Eye.Y,
                Eye.Z);
        }
    }
}
