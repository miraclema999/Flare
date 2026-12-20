using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Drawing.Text;
using System.Runtime.InteropServices;
using Rhino.Display;
using Rhino.Geometry;

namespace FlareSolver
{
    /// <summary>
    /// Cached HUD bitmap: the whole screen-locked disc, colour matrix, reference
    /// wires, title and labels are rasterised with GDI+ and blitted as a single
    /// sprite from a foreground display conduit (so model geometry and textured
    /// previews can never cover it).
    ///
    /// The bitmap is rendered at exactly the display pixel size (1:1) and drawn
    /// at integer screen coordinates; text therefore stays crisp instead of being
    /// downsampled from a supersampled image.
    /// </summary>
    internal sealed class SkyHudBitmap : IDisposable
    {
        internal Bitmap Bitmap;
        internal Bitmap BitmapLinear;
        internal Bitmap BitmapEncoded;
        internal DisplayBitmap Display;
        internal DisplayBitmap DisplayLinear;
        internal DisplayBitmap DisplayEncoded;
        internal double Width;
        internal double Height;
        internal Point2d CenterLocal;
        internal string Key = string.Empty;

        public void Dispose()
        {
            if (Display != null)
            {
                Display.Dispose();
                Display = null;
            }
            if (DisplayLinear != null)
            {
                DisplayLinear.Dispose();
                DisplayLinear = null;
            }
            if (DisplayEncoded != null)
            {
                DisplayEncoded.Dispose();
                DisplayEncoded = null;
            }
            if (Bitmap != null)
            {
                Bitmap.Dispose();
                Bitmap = null;
            }
            if (BitmapLinear != null)
            {
                BitmapLinear.Dispose();
                BitmapLinear = null;
            }
            if (BitmapEncoded != null)
            {
                BitmapEncoded.Dispose();
                BitmapEncoded = null;
            }
        }
    }

    internal static class SolarSkyHudBitmap
    {
        internal static SkyHudBitmap Render(SkyHudLayout layout,
            double radiusPixels, double textScale, bool showTitle,
            bool showHours, bool showSeasons, bool showRings, bool showLegend,
            bool background)
        {
            SolarSkyHud.Bounds(layout, showTitle, showLegend, out var minX,
                out var maxX, out var minY, out var maxY);
            var displayWidth = Math.Max(4.0, (maxX - minX) * radiusPixels);
            var displayHeight = Math.Max(4.0, (maxY - minY) * radiusPixels);
            var largest = Math.Max(displayWidth, displayHeight);
            var resolution = largest > 2048.0 ? 2048.0 / largest : 1.0;
            var width = Math.Max(1, (int)Math.Round(displayWidth * resolution));
            var height = Math.Max(1, (int)Math.Round(displayHeight * resolution));
            var scaleX = width / (maxX - minX);
            var scaleY = height / (maxY - minY);
            var bitmap = new Bitmap(width, height,
                System.Drawing.Imaging.PixelFormat.Format32bppArgb);
            using (var graphics = Graphics.FromImage(bitmap))
            {
                graphics.SmoothingMode = SmoothingMode.AntiAlias;
                graphics.TextRenderingHint = TextRenderingHint.AntiAliasGridFit;
                graphics.Clear(Color.Transparent);
                PointF Map(double x, double y)
                {
                    return new PointF((float)((x - minX) * scaleX),
                        (float)((maxY - y) * scaleY));
                }

                if (background)
                {
                    DrawCard(graphics, width, height);
                }
                var center = Map(0.0, 0.0);
                var radius = (float)(radiusPixels * resolution);
                using (var plate = new SolidBrush(SolarSkyColor.DiscBackground))
                {
                    graphics.FillEllipse(plate, center.X - radius,
                        center.Y - radius, 2.0f * radius, 2.0f * radius);
                }

                using (var brush = new SolidBrush(Color.Black))
                {
                    foreach (var fragment in layout.Fragments)
                    {
                        var color = Average(fragment.ColorA, fragment.ColorB,
                            fragment.ColorC);
                        brush.Color = color;
                        var points = new[]
                        {
                            Map(fragment.A.X, fragment.A.Y),
                            Map(fragment.B.X, fragment.B.Y),
                            Map(fragment.C.X, fragment.C.Y),
                        };
                        graphics.FillPolygon(brush, points);
                    }
                }

                if (showLegend)
                {
                    DrawLegend(graphics, layout, Map);
                }

                var wire = new Pen(SolarSkyColor.Wire, 1.0f);
                var thick = new Pen(SolarSkyColor.Wire, 1.6f);
                foreach (var curve in layout.Curves)
                {
                    if (curve.Points.Length < 2)
                    {
                        continue;
                    }
                    if (curve.Kind == SkyHudCurveKind.Ring && !showRings)
                    {
                        continue;
                    }
                    if (curve.Kind == SkyHudCurveKind.Season && !showSeasons)
                    {
                        continue;
                    }
                    var points = new PointF[curve.Points.Length];
                    for (var index = 0; index < points.Length; index++)
                    {
                        points[index] = Map(curve.Points[index].X,
                            curve.Points[index].Y);
                    }
                    graphics.DrawLines(curve.Width >= 2 ? thick : wire, points);
                }
                wire.Dispose();
                thick.Dispose();

                using (var format = new StringFormat
                {
                    Alignment = StringAlignment.Center,
                    LineAlignment = StringAlignment.Center,
                })
                using (var brush = new SolidBrush(SolarSkyColor.Wire))
                {
                    var fonts = new Dictionary<int, Font>();
                    foreach (var label in layout.Labels)
                    {
                        if (!Visible(label.Kind, showTitle, showHours,
                                showSeasons, showRings, showLegend))
                        {
                            continue;
                        }
                        var heightPx = Math.Max(6.0, label.Height * textScale
                            * resolution);
                        var key = (int)Math.Round(heightPx);
                        if (!fonts.TryGetValue(key, out var font))
                        {
                            font = new Font("Arial", key, GraphicsUnit.Pixel);
                            fonts[key] = font;
                        }
                        brush.Color = label.Color;
                        var point = Map(label.Local.X, label.Local.Y);
                        var anchor = new PointF((float)Math.Round(point.X),
                            (float)Math.Round(point.Y));
                        if (label.Kind == SkyHudLabelKind.Hour)
                        {
                            // The hour numbers sit on the sun path; a small white
                            // backing keeps them readable over the curves.
                            var size = graphics.MeasureString(label.Text, font);
                            using (var halo = new SolidBrush(
                                Color.FromArgb(225, 255, 255, 255)))
                            {
                                graphics.FillRectangle(halo,
                                    anchor.X - size.Width * 0.5f - 1.0f,
                                    anchor.Y - size.Height * 0.5f - 1.0f,
                                    size.Width + 2.0f, size.Height + 2.0f);
                            }
                        }
                        // Integer text anchors keep GDI+ from resampling glyphs.
                        graphics.DrawString(label.Text, font, brush, anchor,
                            format);
                    }
                    foreach (var font in fonts.Values)
                    {
                        font.Dispose();
                    }
                }
            }
            var linear = ToLinearBitmap(bitmap);
            var encoded = ToEncodedBitmap(bitmap);
            return new SkyHudBitmap
            {
                Bitmap = bitmap,
                BitmapLinear = linear,
                BitmapEncoded = encoded,
                Display = new DisplayBitmap(bitmap),
                DisplayLinear = new DisplayBitmap(linear),
                DisplayEncoded = new DisplayBitmap(encoded),
                Width = displayWidth,
                Height = displayHeight,
                CenterLocal = new Point2d(0.5 * (minX + maxX),
                    0.5 * (minY + maxY)),
            };
        }

        /// <summary>
        /// Copy with sRGB decoded to linear. Display modes that pre-process
        /// textures (LinearWorkflow) encode sprites once more, which washes the
        /// HUD out; drawing this copy cancels that encode exactly.
        /// </summary>
        private static Bitmap ToLinearBitmap(Bitmap source)
        {
            var copy = source.Clone(
                new Rectangle(0, 0, source.Width, source.Height),
                PixelFormat.Format32bppArgb);
            var data = copy.LockBits(
                new Rectangle(0, 0, copy.Width, copy.Height),
                ImageLockMode.ReadWrite, PixelFormat.Format32bppArgb);
            try
            {
                var stride = Math.Abs(data.Stride);
                var bytes = new byte[stride * copy.Height];
                Marshal.Copy(data.Scan0, bytes, 0, bytes.Length);
                for (var index = 0; index < bytes.Length; index += 4)
                {
                    bytes[index] = LinearByte(bytes[index]);
                    bytes[index + 1] = LinearByte(bytes[index + 1]);
                    bytes[index + 2] = LinearByte(bytes[index + 2]);
                }
                Marshal.Copy(bytes, 0, data.Scan0, bytes.Length);
            }
            finally
            {
                copy.UnlockBits(data);
            }
            return copy;
        }

        private static byte LinearByte(byte value)
        {
            var srgb = value / 255.0;
            var linear = srgb <= 0.04045
                ? srgb / 12.92
                : Math.Pow((srgb + 0.055) / 1.055, 2.4);
            return (byte)Math.Round(linear * 255.0);
        }

        /// <summary>
        /// Copy with sRGB encoded once more. Display modes that only decode
        /// textures (pre-process without a framebuffer encode) darken sprites;
        /// drawing this copy cancels that decode.
        /// </summary>
        private static Bitmap ToEncodedBitmap(Bitmap source)
        {
            var copy = source.Clone(
                new Rectangle(0, 0, source.Width, source.Height),
                PixelFormat.Format32bppArgb);
            var data = copy.LockBits(
                new Rectangle(0, 0, copy.Width, copy.Height),
                ImageLockMode.ReadWrite, PixelFormat.Format32bppArgb);
            try
            {
                var stride = Math.Abs(data.Stride);
                var bytes = new byte[stride * copy.Height];
                Marshal.Copy(data.Scan0, bytes, 0, bytes.Length);
                for (var index = 0; index < bytes.Length; index += 4)
                {
                    bytes[index] = EncodeByte(bytes[index]);
                    bytes[index + 1] = EncodeByte(bytes[index + 1]);
                    bytes[index + 2] = EncodeByte(bytes[index + 2]);
                }
                Marshal.Copy(bytes, 0, data.Scan0, bytes.Length);
            }
            finally
            {
                copy.UnlockBits(data);
            }
            return copy;
        }

        private static byte EncodeByte(byte value)
        {
            var linear = value / 255.0;
            var encoded = linear <= 0.0031308
                ? 12.92 * linear
                : 1.055 * Math.Pow(linear, 1.0 / 2.4) - 0.055;
            return (byte)Math.Round(Math.Clamp(encoded, 0.0, 1.0) * 255.0);
        }

        private static bool Visible(SkyHudLabelKind kind, bool showTitle,
            bool showHours, bool showSeasons, bool showRings, bool showLegend)
        {
            switch (kind)
            {
                case SkyHudLabelKind.Title:
                    return showTitle;
                case SkyHudLabelKind.Hour:
                    return showHours;
                case SkyHudLabelKind.Season:
                    return showSeasons;
                case SkyHudLabelKind.Ring:
                    return showRings;
                case SkyHudLabelKind.LegendTick:
                case SkyHudLabelKind.LegendRow:
                case SkyHudLabelKind.LegendAxis:
                    return showLegend;
                default:
                    return true;
            }
        }

        private static Color Average(Color a, Color b, Color c)
        {
            return Color.FromArgb((a.R + b.R + c.R) / 3, (a.G + b.G + c.G) / 3,
                (a.B + b.B + c.B) / 3);
        }

        private static void DrawCard(Graphics graphics, int width, int height)
        {
            const float inset = 1.0f;
            const float radius = 4.0f;
            using (var path = new GraphicsPath())
            {
                var left = inset;
                var top = inset;
                var right = width - inset;
                var bottom = height - inset;
                var diameter = 2.0f * radius;
                path.AddArc(left, top, diameter, diameter, 180, 90);
                path.AddArc(right - diameter, top, diameter, diameter, 270, 90);
                path.AddArc(right - diameter, bottom - diameter, diameter,
                    diameter, 0, 90);
                path.AddArc(left, bottom - diameter, diameter, diameter, 90, 90);
                path.CloseFigure();
                using (var fill = new SolidBrush(Color.White))
                using (var border = new Pen(Color.FromArgb(160, 43, 47, 54), 1.0f))
                {
                    graphics.FillPath(fill, path);
                    graphics.DrawPath(border, path);
                }
            }
        }

        private static void DrawLegend(Graphics graphics, SkyHudLayout layout,
            Func<double, double, PointF> map)
        {
            var x0 = -0.5 * layout.LegendWidth;
            var yTop = -1.16;
            var cellWidth = layout.LegendWidth / layout.LegendColumns;
            var cellHeight = layout.LegendHeight / layout.LegendRows;
            using (var brush = new SolidBrush(Color.Black))
            {
                for (var row = 0; row < layout.LegendRows; row++)
                {
                    var y1 = yTop - row * cellHeight;
                    var y0 = y1 - cellHeight;
                    for (var column = 0; column < layout.LegendColumns; column++)
                    {
                        var x1 = x0 + column * cellWidth;
                        var x2 = x1 + cellWidth;
                        var a = map(x1, y1);
                        var b = map(x2, y0);
                        brush.Color = layout.Legend[row][column];
                        graphics.FillRectangle(brush, a.X, a.Y, b.X - a.X,
                            b.Y - a.Y);
                    }
                }
            }
            var topLeft = map(x0, yTop);
            var bottomRight = map(x0 + layout.LegendWidth,
                yTop - layout.LegendHeight);
            using (var border = new Pen(SolarSkyColor.Wire, 1.0f))
            {
                graphics.DrawRectangle(border, topLeft.X, topLeft.Y,
                    bottomRight.X - topLeft.X, bottomRight.Y - topLeft.Y);
            }
        }
    }
}
