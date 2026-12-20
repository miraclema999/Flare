using System;
using System.Drawing;
using Grasshopper.GUI.Canvas;
using Grasshopper.Kernel;
using Grasshopper.Kernel.Attributes;

namespace FlareSolver
{
    /// <summary>
    /// Draws two separator rules in the HOY component: one under the global HOY
    /// query inputs and one under the global HOY outputs, so the single-detector
    /// detail group reads as a separate block. Nothing is moved or re-registered;
    /// the lines follow the parameter bounds GH computes.
    /// </summary>
    internal sealed class FlareHoyAttributes : GH_ComponentAttributes
    {
        private const int InputAbove = 1;   // _hoys, last global input
        private const int InputBelow = 2;   // detail_, first detail input
        private const int OutputAbove = 6;  // statuses, last global output
        private const int OutputBelow = 7;  // detail_times, first detail output

        internal FlareHoyAttributes(IGH_Component owner)
            : base(owner)
        {
        }

        protected override void Render(GH_Canvas canvas, Graphics graphics,
            GH_CanvasChannel channel)
        {
            base.Render(canvas, graphics, channel);
            if (channel != GH_CanvasChannel.Objects)
            {
                return;
            }
            try
            {
                var parameters = Owner.Params;
                DrawRule(graphics, parameters.Input, InputAbove, InputBelow);
                DrawRule(graphics, parameters.Output, OutputAbove, OutputBelow);
            }
            catch
            {
                // Repaint only; never disturb the component.
            }
        }

        private static void DrawRule(Graphics graphics,
            System.Collections.Generic.IList<IGH_Param> parameters, int above, int below)
        {
            if (parameters.Count <= Math.Max(above, below))
            {
                return;
            }
            var top = parameters[above].Attributes.Bounds;
            var bottom = parameters[below].Attributes.Bounds;
            var y = (top.Bottom + bottom.Top) * 0.5f;
            var left = top.Left + 4f;
            var right = top.Right - 4f;
            if (right <= left)
            {
                return;
            }
            using (var pen = new Pen(Color.FromArgb(110, 60, 60, 60), 1f))
            {
                graphics.DrawLine(pen, left, y, right, y);
            }
        }
    }
}
