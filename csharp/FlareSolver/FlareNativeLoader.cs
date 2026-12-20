using System;
using System.Collections.Generic;
using System.IO;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace FlareSolver
{
    /// <summary>
    /// Locates flare_ffi.dll next to the plugin instead of a fixed path.
    ///
    /// Official Yak layout (developer.rhino3d.com/guides/yak/the-anatomy-of-a-package):
    /// plugins and their native/support DLLs sit in the same (top level) package
    /// folder, and Yak installs a package into
    /// %APPDATA%\McNeel\Rhinoceros\packages\&lt;rhino version&gt;\&lt;name&gt;\&lt;version&gt;\.
    /// Grasshopper loads .gha files from bytes, which leaves
    /// Assembly.Location empty, but its component proxy still reports the file
    /// it came from (<see cref="Grasshopper.Kernel.IGH_ObjectProxy.Location"/>),
    /// so the plugin asks its own proxies for the install folder.
    /// </summary>
    internal static class FlareNativeLoader
    {
        private const string FileName = "flare_ffi.dll";

        private static string _resolved = string.Empty;
        private static bool _installed;
        private static string _hash8;

        /// <summary>Absolute path of the loaded flare_ffi.dll, or empty.</summary>
        internal static string Resolved => _resolved;

        /// <summary>
        /// First 8 hex characters of the loaded flare_ffi.dll SHA-256, or empty
        /// when the file cannot be read. The report prints it so a stale
        /// package copy (`yak install` does not overwrite a same-version
        /// package) can never masquerade as the freshly built binary.
        /// </summary>
        internal static string ResolvedHash8
        {
            get
            {
                if (_hash8 != null)
                {
                    return _hash8;
                }
                _hash8 = string.Empty;
                try
                {
                    if (!string.IsNullOrEmpty(_resolved) && File.Exists(_resolved))
                    {
                        using (var stream = File.OpenRead(_resolved))
                        using (var sha = System.Security.Cryptography.SHA256.Create())
                        {
                            var digest = sha.ComputeHash(stream);
                            var text = new System.Text.StringBuilder(8);
                            for (var index = 0; index < 4; index++)
                            {
                                text.Append(digest[index].ToString(
                                    "x2", System.Globalization.CultureInfo.InvariantCulture));
                            }
                            _hash8 = text.ToString();
                        }
                    }
                }
                catch (Exception)
                {
                    _hash8 = string.Empty;
                }
                return _hash8;
            }
        }

        [ModuleInitializer]
        internal static void Install()
        {
            if (_installed)
            {
                return;
            }
            _installed = true;
            try
            {
                NativeLibrary.SetDllImportResolver(
                    typeof(FlareNativeLoader).Assembly, Resolve);
            }
            catch (InvalidOperationException)
            {
                // A resolver is already registered for this assembly.
            }
        }

        private static IntPtr Resolve(string libraryName, Assembly assembly,
            DllImportSearchPath? searchPath)
        {
            if (!string.Equals(libraryName, FlareNative.Dll,
                    StringComparison.OrdinalIgnoreCase))
            {
                return IntPtr.Zero;
            }
            foreach (var candidate in Candidates())
            {
                try
                {
                    if (!File.Exists(candidate))
                    {
                        continue;
                    }
                    var handle = NativeLibrary.Load(candidate);
                    _resolved = candidate;
                    return handle;
                }
                catch (Exception)
                {
                    // Try the next candidate.
                }
            }
            return IntPtr.Zero;
        }

        private static IEnumerable<string> Candidates()
        {
            // 1) Explicit override for development: a file or a folder.
            var raw = Environment.GetEnvironmentVariable("FLARE_FFI_DLL");
            if (!string.IsNullOrWhiteSpace(raw))
            {
                yield return Directory.Exists(raw)
                    ? Path.Combine(raw, FileName)
                    : raw;
            }
            // 2) The folder this plugin was installed into (Yak package or
            //    a manual copy into Grasshopper\Libraries).
            var plugin = PluginDirectory();
            if (!string.IsNullOrEmpty(plugin))
            {
                yield return Path.Combine(plugin, FileName);
            }
            // 3) Next to the assembly, when it was loaded from a file.
            var location = typeof(FlareNativeLoader).Assembly.Location;
            if (!string.IsNullOrEmpty(location))
            {
                yield return Path.Combine(Path.GetDirectoryName(location) ?? string.Empty,
                    FileName);
            }
            // 4) The host directory, then this machine's development layout.
            yield return Path.Combine(AppDomain.CurrentDomain.BaseDirectory, FileName);
            yield return Path.Combine(@"D:\Flare\dist", FileName);
        }

        private static string PluginDirectory()
        {
            try
            {
                var server = Grasshopper.Instances.ComponentServer;
                if (server == null)
                {
                    return null;
                }
                foreach (var proxy in server.ObjectProxies)
                {
                    if (proxy == null || proxy.LibraryGuid != FlareSolverInfo.AssemblyId)
                    {
                        continue;
                    }
                    var location = proxy.Location;
                    if (!string.IsNullOrEmpty(location))
                    {
                        return Path.GetDirectoryName(location);
                    }
                }
            }
            catch (Exception)
            {
                // Grasshopper may still be starting up.
            }
            return null;
        }
    }
}
