using System;
using System.Drawing;
using Grasshopper.GUI;
using Grasshopper.GUI.Canvas;
using Grasshopper.Kernel;
using Grasshopper.Kernel.Attributes;

namespace FlareSolver
{
    /// <summary>
    /// Adds the Solver's progress band under the component: one track, one fill
    /// and two text lines, plus the layout growth that keeps the four output
    /// grips aligned with the first input rows.
    /// </summary>
    internal sealed class FlareSolverAttributes : GH_ComponentAttributes
    {
        private const float BarArea = 58f;
        private const float MinWidth = 210f;
        private const float BarHeight = 9f;
        private const float Pad = 6f;
        private const float Gap = 4f;

        internal FlareSolverAttributes(IGH_Component owner)
            : base(owner)
        {
        }

        protected override void Layout()
        {
            base.Layout();
            try
            {
                var bounds = Bounds;
                var inner = m_innerBounds;
                bounds.Height += BarArea;
                inner.Height += BarArea;
                var widen = 0f;
                if (bounds.Width < MinWidth)
                {
                    // Grow to the right only; the capsule stays where GH put it.
                    widen = MinWidth - bounds.Width;
                    bounds.Width += widen;
                }
                Bounds = bounds;
                m_innerBounds = inner;
                AlignOutputsToInputs(widen);
            }
            catch
            {
                // Layout must never be able to break the solve.
            }
        }

        /// <summary>
        /// Spread the output grips evenly over the input rows that sit above the
        /// progress band, instead of stacking them on the first rows.
        /// </summary>
        private void AlignOutputsToInputs(float widen)
        {
            var inputs = Owner.Params.Input;
            var outputs = Owner.Params.Output;
            if (inputs.Count == 0 || outputs.Count == 0)
            {
                return;
            }
            var top = inputs[0].Attributes.Bounds.Y;
            var bottom = inputs[inputs.Count - 1].Attributes.Bounds.Y;
            for (var index = 0; index < outputs.Count; index++)
            {
                var fraction = outputs.Count == 1
                    ? 0.5
                    : index / (double)(outputs.Count - 1);
                var bounds = outputs[index].Attributes.Bounds;
                bounds.Y = (float)(top + (bottom - top) * fraction);
                bounds.X += widen;
                outputs[index].Attributes.Bounds = bounds;
            }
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
                DrawProgressBand(graphics);
            }
            catch
            {
                // Painting is best effort; the solve result still publishes.
            }
        }

        private void DrawProgressBand(Graphics graphics)
        {
            var owner = Owner as FlareSolverComponent;
            if (owner == null)
            {
                return;
            }
            var state = owner.Progress;
            // The capsule (m_innerBounds) is only the central icon column; the
            // progress band spans the whole component.
            var area = Bounds;
            if (area.Width < 40f || area.Height < 30f)
            {
                return;
            }
            // Rule between the normal pin area and the progress band.
            var inputs = owner.Params.Input;
            if (inputs.Count > 0)
            {
                var ruleY = inputs[inputs.Count - 1].Attributes.Bounds.Bottom + 5f;
                if (ruleY < area.Bottom - 8f)
                {
                    using (var pen = new Pen(Color.FromArgb(110, 60, 60, 60), 1f))
                    {
                        graphics.DrawLine(pen, area.Left + Pad, ruleY,
                            area.Right - Pad, ruleY);
                    }
                }
            }
            var barLeft = area.Left + Pad;
            var barWidth = Math.Max(10f, area.Width - 2f * Pad);
            var barTop = area.Bottom - Pad - BarHeight;
            using (var track = new SolidBrush(Color.FromArgb(26, 0, 0, 0)))
            {
                graphics.FillRectangle(track, barLeft, barTop, barWidth, BarHeight);
            }
            var progress = state.Progress;
            if (progress > 0.0)
            {
                var color = state.Stage == "done"
                    ? Color.FromArgb(160, 110, 170, 110)
                    : Color.FromArgb(205, 52, 132, 214);
                using (var fill = new SolidBrush(color))
                {
                    graphics.FillRectangle(fill, barLeft, barTop,
                        (float)(barWidth * Math.Min(1.0, progress)), BarHeight);
                }
            }
            if (state.Stage == "idle")
            {
                return;
            }
            var lineHeight = GH_FontServer.Small.GetHeight(graphics);
            var textTop = barTop - Gap - (2f * lineHeight + 1f);
            var percent = (int)Math.Round(progress * 100.0);
            var elapsed = state.ElapsedSeconds;
            var headline = elapsed > 0.5
                ? string.Format("{0}%  {1:0}s", percent, elapsed)
                : string.Format("{0}%", percent);
            using (var format = new StringFormat
            {
                Trimming = StringTrimming.EllipsisCharacter,
                FormatFlags = StringFormatFlags.NoWrap,
            })
            using (var brush = new SolidBrush(Color.FromArgb(225, 20, 20, 20)))
            {
                var line = new RectangleF(barLeft, textTop, barWidth, lineHeight);
                graphics.DrawString(headline, GH_FontServer.Small, brush, line, format);
                line.Y += lineHeight;
                graphics.DrawString(state.Stage, GH_FontServer.Small, brush, line, format);
            }
        }
    }
}
