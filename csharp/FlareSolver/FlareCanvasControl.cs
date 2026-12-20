using System;
using System.Diagnostics;
using System.Runtime.InteropServices;
using Grasshopper.Kernel;

namespace FlareSolver
{
    /// <summary>
    /// UI-thread helpers around the blocking native solve: freeze the Grasshopper
    /// canvas so the document cannot be re-solved mid-run, pump messages on a
    /// fixed cadence, and detect an Esc key that belongs to this Rhino process.
    /// </summary>
    internal static class FlareCanvasControl
    {
        private const int VkEscape = 0x1B;
        private static readonly uint RhinoProcessId = (uint)Process.GetCurrentProcess().Id;

        [DllImport("user32.dll")]
        private static extern short GetAsyncKeyState(int key);

        [DllImport("user32.dll")]
        private static extern IntPtr GetForegroundWindow();

        [DllImport("user32.dll")]
        private static extern uint GetWindowThreadProcessId(IntPtr window, out uint processId);

        internal static bool Freeze()
        {
            try
            {
                var canvas = Grasshopper.Instances.ActiveCanvas;
                if (canvas == null)
                {
                    return false;
                }
                canvas.Enabled = false;
                return true;
            }
            catch
            {
                return false;
            }
        }

        internal static void Thaw(bool frozen)
        {
            if (!frozen)
            {
                return;
            }
            try
            {
                var canvas = Grasshopper.Instances.ActiveCanvas;
                if (canvas != null)
                {
                    canvas.Enabled = true;
                    canvas.Refresh();
                }
            }
            catch
            {
                // A broken canvas must not mask the solve outcome.
            }
        }

        /// <summary>
        /// The mouse-button gate is mandatory: DoEvents without it swallows the
        /// mouse-up of a drag and the canvas loses pan/double-click afterwards.
        /// </summary>
        internal static void Pump()
        {
            try
            {
                if (System.Windows.Forms.Control.MouseButtons
                    != System.Windows.Forms.MouseButtons.None)
                {
                    return;
                }
                Grasshopper.Instances.ActiveCanvas?.Refresh();
                Rhino.RhinoApp.Wait();
                System.Windows.Forms.Application.DoEvents();
            }
            catch
            {
                // Never let a paint problem break the solve.
            }
        }

        /// <summary>
        /// True only while this process owns the foreground window, so pressing
        /// Esc in another application never cancels a running solve.
        /// </summary>
        internal static bool EscapeInForeground()
        {
            try
            {
                if ((GetAsyncKeyState(VkEscape) & 0x8000) == 0)
                {
                    return false;
                }
                var foreground = GetForegroundWindow();
                if (foreground == IntPtr.Zero)
                {
                    return false;
                }
                GetWindowThreadProcessId(foreground, out var processId);
                return processId == RhinoProcessId;
            }
            catch
            {
                return false;
            }
        }
    }
}
