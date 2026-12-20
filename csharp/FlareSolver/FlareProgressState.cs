using System;
using System.Diagnostics;

namespace FlareSolver
{
    /// <summary>
    /// Per-instance progress for the Solver's drawn bar. The native solve runs on
    /// a worker thread while the attributes read it from the UI thread, so every
    /// field is locked and the reported fraction never moves backwards.
    /// </summary>
    internal sealed class FlareProgressState
    {
        private readonly object _gate = new object();
        private readonly Stopwatch _clock = new Stopwatch();
        private double _progress;
        private string _stage = "idle";
        private bool _running;
        private int _chunks;
        private int _estimate = 1;
        private bool _cancel;

        internal double Progress
        {
            get { lock (_gate) { return _progress; } }
        }

        internal string Stage
        {
            get { lock (_gate) { return _stage; } }
        }

        internal bool Running
        {
            get { lock (_gate) { return _running; } }
        }

        internal double ElapsedSeconds
        {
            get { lock (_gate) { return _clock.Elapsed.TotalSeconds; } }
        }

        internal bool CancelRequested
        {
            get { lock (_gate) { return _cancel; } }
            set { lock (_gate) { _cancel = value; } }
        }

        /// <summary>Marks the start of a real solve (cache hits never call this).</summary>
        internal void Begin(string stage)
        {
            lock (_gate)
            {
                _progress = 0.02;
                _stage = stage;
                _running = true;
                _chunks = 0;
                _cancel = false;
                _clock.Restart();
            }
        }

        internal void SetEstimate(int chunks)
        {
            lock (_gate)
            {
                _estimate = Math.Max(1, chunks);
            }
        }

        internal void Update(double progress, string stage)
        {
            lock (_gate)
            {
                if (!_running)
                {
                    return;
                }
                var value = Math.Min(0.99, Math.Max(0.0, progress));
                if (value > _progress)
                {
                    _progress = value;
                }
                if (!string.IsNullOrEmpty(stage))
                {
                    _stage = stage;
                }
            }
        }

        /// <summary>One native chunk boundary: 0.08..0.95 of the bar.</summary>
        internal void ReportChunk(int chunk)
        {
            lock (_gate)
            {
                if (!_running)
                {
                    return;
                }
                if (chunk > _chunks)
                {
                    _chunks = chunk;
                }
                var seen = Math.Min(_chunks, _estimate);
                _stage = string.Format("solving chunk {0}/{1}", seen, _estimate);
                var fraction = 0.08 + 0.87 * seen / (double)_estimate;
                if (fraction > _progress)
                {
                    _progress = Math.Min(0.95, fraction);
                }
            }
        }

        /// <summary>
        /// Terminal state: success fills the bar, cancel/failure reset it to 0%
        /// so a stale green bar never survives.
        /// </summary>
        internal void Finish(bool success, bool cancelled)
        {
            lock (_gate)
            {
                _running = false;
                _cancel = false;
                _clock.Stop();
                if (cancelled)
                {
                    _progress = 0.0;
                    _stage = "cancelled";
                }
                else if (success)
                {
                    _progress = 1.0;
                    _stage = "done";
                }
                else
                {
                    _progress = 0.0;
                    _stage = "failed";
                }
            }
        }
    }
}
