using System;
using System.Globalization;
using GH_IO.Serialization;
using Grasshopper.Kernel;
using Grasshopper.Kernel.Types;

namespace FlareSolver
{
    /// <summary>
    /// `visset` payload: a shallow reference to the immutable result of a
    /// <see cref="FlareSkyDiscComponent"/> run. All display parameters live on
    /// the viewer components; only the result travels through this wire.
    ///
    /// The heavy fragment array is deliberately not serialized into the .gh:
    /// on document load the value is null until the analysis battery solves
    /// again, and the viewers report "recompute the analysis".
    /// </summary>
    public sealed class FlareSkyVisualSetGoo : GH_Goo<SkyDiscResult>
    {
        public FlareSkyVisualSetGoo()
        {
            Value = null;
        }

        public FlareSkyVisualSetGoo(SkyDiscResult value)
        {
            Value = value;
        }

        public override bool IsValid => Value != null;

        public override string TypeName => "Flare Sky Visual Set";

        public override string TypeDescription =>
            "Sky disc result (fragments, colors, site) for the Flare Sky Disc / " +
            "Sky Dome viewer batteries.";

        public override IGH_Goo Duplicate()
        {
            // Shallow: every consumer shares the same immutable result.
            return new FlareSkyVisualSetGoo(Value);
        }

        public override string ToString()
        {
            return Value == null
                ? "Flare Sky Visual Set (recompute the analysis)"
                : Value.Summary();
        }

        public override bool Write(GH_IWriter writer)
        {
            var value = Value;
            writer.SetInt32("revision", value == null ? 0 : (int)value.Revision);
            writer.SetInt32("fragments", value == null ? 0 : value.Fragments.Length);
            writer.SetInt32("risk_faces", value == null ? 0 : value.RiskFaces.Length);
            return true;
        }

        public override bool Read(GH_IReader reader)
        {
            // The result is transient by design: the analysis battery rebuilds
            // it on the next solution, so a reloaded document shows a clear
            // "recompute" state instead of a stale fragment dump.
            Value = null;
            return true;
        }
    }
}
