using System;
using Rhino.Display;
using Rhino.Geometry;

namespace FlareSolver
{
    /// <summary>
    /// Draws the viewer's HUD in <c>DrawForeground</c>, i.e. after every scene
    /// object and every Grasshopper preview, with depth testing/writing off.
    /// This is what keeps the HUD above textured meshes/pictures that are drawn
    /// later in the preview pass (the user's satellite-image case).
    /// </summary>
    internal sealed class SkyHudConduit : DisplayConduit
    {
        private readonly WeakReference<FlareSkyDiscViewerComponent> _owner;

        internal SkyHudConduit(FlareSkyDiscViewerComponent owner)
        {
            _owner = new WeakReference<FlareSkyDiscViewerComponent>(owner);
        }

        protected override void DrawForeground(DrawEventArgs e)
        {
            base.DrawForeground(e);
            if (!_owner.TryGetTarget(out var owner) || owner == null)
            {
                Enabled = false;
                return;
            }
            owner.DrawHudOnTop(e.Display, e.Viewport);
        }
    }
}
