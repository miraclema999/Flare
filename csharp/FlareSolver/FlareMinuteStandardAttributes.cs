using System;
using System.Drawing;
using Grasshopper.GUI.Canvas;
using Grasshopper.Kernel;
using Grasshopper.Kernel.Attributes;

namespace FlareSolver
{
    /// <summary>
    /// Draws a horizontal rule between the base inputs (_run_id /
    /// detector_ / standard_) and the S4-only parameter block
    /// (age_ .. model_).
    /// </summary>
    internal sealed class FlareMinuteStandardAttributes : GH_ComponentAttributes
    {
        private const int FirstS4Input = 3;
        private const float Pad = 6f;

        internal FlareMinuteStandardAttributes(IGH_Component owner)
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
                var inputs = Owner.Params.Input;
                if (inputs.Count <= FirstS4Input)
                {
                    return;
                }
                var above = inputs[FirstS4Input - 1].Attributes.Bounds;
                var below = inputs[FirstS4Input].Attributes.Bounds;
                var y = above.Bottom + 0.5f * (below.Top - above.Bottom);
                if (y < above.Bottom || y > below.Top)
                {
                    y = above.Bottom + 1.0f;
                }
                var area = Bounds;
                if (area.Width < 40f || y < area.Top || y > area.Bottom)
                {
                    return;
                }
                var left = area.Left + Pad;
                var right = Math.Max(left + 8f,
                    Math.Min(area.Right - Pad, above.Right));
                using (var pen = new Pen(Color.FromArgb(120, 60, 60, 60), 1f))
                {
                    graphics.DrawLine(pen, left, y, right, y);
                }
            }
            catch
            {
                // Painting is best effort.
            }
        }
    }
}
