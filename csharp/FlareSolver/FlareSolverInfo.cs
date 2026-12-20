using System;
using System.Drawing;
using Grasshopper.Kernel;

namespace FlareSolver
{
    public class FlareSolverInfo : GH_AssemblyInfo
    {
        /// <summary>Stable library id, shared with <see cref="FlareNativeLoader"/>.</summary>
        internal static readonly Guid AssemblyId =
            new Guid("c3f1c3a2-45a1-4f2b-9a6f-6a1d2b7e5c88");

        public override string Name => "Flare";

        public override Bitmap Icon => FlareIcons.Assembly;

        public override string Description =>
            "Native glare solver and Annual/HOY readers over flare_ffi.";

        public override Guid Id => AssemblyId;
    }
}
