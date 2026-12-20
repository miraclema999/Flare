using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Windows.Forms;
using GH_IO.Serialization;
using Grasshopper.Kernel;

namespace FlareSolver
{
    /// <summary>
    /// Minimal template picker: lists .gh/.ghx files from the package
    /// "templates" folder in the component context menu and merges the
    /// selected definition into the active Grasshopper document.
    /// </summary>
    public class FlareExamplesComponent : GH_Component
    {
        private const int OutTemplatePath = 0;
        private static readonly Guid ExamplesGuid =
            new Guid("66c648d4-4712-4a03-a405-a4c02cefaf5a");

        private string _lastTemplate;

        public FlareExamplesComponent()
            : base("Flare Examples", "FlareExamples",
                   "Right-click → Examples to insert a pre-wired Flare " +
                   "workflow from the package templates folder (12.1–12.10 " +
                   "recipes, minimal_annual, Template01).",
                   "Flare", "Examples")
        {
        }

        public override Guid ComponentGuid => ExamplesGuid;

        public override GH_Exposure Exposure => GH_Exposure.primary;

        protected override Bitmap Icon => FlareIcons.Assembly;

        protected override void RegisterInputParams(GH_InputParamManager pManager)
        {
        }

        protected override void RegisterOutputParams(GH_OutputParamManager pManager)
        {
            pManager.AddTextParameter("template_path", "P",
                "Path of the last inserted template.", GH_ParamAccess.item);
            FlarePins.UseFullNames(this);
        }

        protected override void SolveInstance(IGH_DataAccess DA)
        {
            DA.SetData(OutTemplatePath, _lastTemplate ??
                "Right-click → Examples");
            Message = _lastTemplate == null
                ? "right-click → Examples"
                : Path.GetFileName(_lastTemplate);
        }

        protected override void AppendAdditionalComponentMenuItems(
            ToolStripDropDown menu)
        {
            base.AppendAdditionalComponentMenuItems(menu);

            var templates = FindTemplates();
            menu.Items.Add(new ToolStripSeparator());
            if (templates.Count == 0)
            {
                menu.Items.Add(new ToolStripMenuItem(
                    "No templates found (package templates folder is missing)")
                {
                    Enabled = false,
                });
                return;
            }

            var root = new ToolStripMenuItem("Examples");
            foreach (var template in templates)
            {
                var item = new ToolStripMenuItem(template.Name);
                var path = template.Path;
                item.Click += (sender, args) => LoadTemplate(path);
                root.DropDownItems.Add(item);
            }
            menu.Items.Add(root);
        }

        private void LoadTemplate(string path)
        {
            var document = Grasshopper.Instances.ActiveCanvas?.Document;
            if (document == null)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error,
                    "No active Grasshopper document.");
                return;
            }

            try
            {
                var archive = new GH_Archive();
                if (!archive.ReadFromFile(path))
                {
                    AddRuntimeMessage(GH_RuntimeMessageLevel.Error,
                        "Could not read template: " + path);
                    return;
                }

                var templateDocument = new GH_Document();
                if (!archive.ExtractObject(templateDocument, "Definition"))
                {
                    AddRuntimeMessage(GH_RuntimeMessageLevel.Error,
                        "Template has no Definition object: " + path);
                    return;
                }

                // Let each object collect its data before merging. This is
                // what keeps the wire connectivity when using MergeDocument.
                foreach (var obj in templateDocument.Objects)
                {
                    if (obj is GH_ActiveObject active)
                    {
                        active.CollectData();
                    }
                }

                // Repeated imports of the same template would otherwise
                // collide on the serialized object IDs.
                templateDocument.MutateAllIds();

                // Offset so the template does not sit exactly on top of the
                // Examples component.
                foreach (var obj in templateDocument.Objects)
                {
                    if (obj.Attributes == null)
                    {
                        continue;
                    }
                    var pivot = obj.Attributes.Pivot;
                    obj.Attributes.Pivot = new PointF(
                        pivot.X + 40.0f, pivot.Y + 40.0f);
                }

                if (!document.MergeDocument(templateDocument, true, true))
                {
                    AddRuntimeMessage(GH_RuntimeMessageLevel.Error,
                        "MergeDocument failed for template: " + path);
                    return;
                }

                document.ExpirePreview(true);
                document.NewSolution(true);
                _lastTemplate = path;
                Message = Path.GetFileName(path);
                ExpireSolution(true);
            }
            catch (Exception error)
            {
                AddRuntimeMessage(GH_RuntimeMessageLevel.Error,
                    "Template load failed: " + error.Message);
            }
        }

        private static List<string> TemplateRoots()
        {
            var roots = new List<string>();
            var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            Action<string> addRoot = folder =>
            {
                if (string.IsNullOrEmpty(folder))
                {
                    return;
                }
                var templates = Path.Combine(folder, "templates");
                if (seen.Add(templates))
                {
                    roots.Add(templates);
                }
            };

            // Yak can load the GHA from a byte array, in which case
            // Assembly.Location is empty. Prefer the component proxy's real
            // package path, then fall back to the installed Yak package tree.
            try
            {
                addRoot(Path.GetDirectoryName(
                    typeof(FlareExamplesComponent).Assembly.Location));
            }
            catch
            {
            }
            try
            {
                foreach (var proxy in Grasshopper.Instances.ComponentServer
                    .ObjectProxies)
                {
                    try
                    {
                        if (proxy == null
                            || (proxy.Guid != ExamplesGuid
                                && proxy.Desc != null
                                && !string.Equals(proxy.Desc.Name,
                                    "Flare Examples",
                                    StringComparison.OrdinalIgnoreCase)))
                        {
                            continue;
                        }
                        var location = proxy.Location;
                        if (!string.IsNullOrEmpty(location))
                        {
                            addRoot(Path.GetDirectoryName(location));
                        }
                    }
                    catch
                    {
                    }
                }
            }
            catch
            {
            }
            try
            {
                var packages = Path.Combine(
                    Environment.GetFolderPath(
                        Environment.SpecialFolder.ApplicationData),
                    "McNeel", "Rhinoceros", "packages");
                if (Directory.Exists(packages))
                {
                    var candidates = Directory.EnumerateDirectories(
                            packages)
                        .SelectMany(platform => Directory.EnumerateDirectories(
                            platform, "Flare",
                            SearchOption.TopDirectoryOnly))
                        .Where(flare => Directory.Exists(flare))
                        .OrderByDescending(flare => flare,
                            StringComparer.OrdinalIgnoreCase);
                    foreach (var flare in candidates)
                    {
                        foreach (var version in Directory.EnumerateDirectories(
                            flare).OrderByDescending(version => version,
                                StringComparer.OrdinalIgnoreCase))
                        {
                            addRoot(version);
                        }
                    }
                }
            }
            catch
            {
            }
            return roots;
        }

        private static List<TemplateItem> FindTemplates()
        {
            foreach (var root in TemplateRoots())
            {
                if (!Directory.Exists(root))
                {
                    continue;
                }
                var result = new List<TemplateItem>();
                foreach (var path in Directory.EnumerateFiles(
                    root, "*.*", SearchOption.AllDirectories))
                {
                    var extension = Path.GetExtension(path);
                    if (!string.Equals(extension, ".ghx",
                            StringComparison.OrdinalIgnoreCase)
                        && !string.Equals(extension, ".gh",
                            StringComparison.OrdinalIgnoreCase))
                    {
                        continue;
                    }
                    var relative = path.Substring(root.Length)
                        .TrimStart(Path.DirectorySeparatorChar,
                            Path.AltDirectorySeparatorChar);
                    var name = Path.GetFileNameWithoutExtension(path)
                        .Replace('_', ' ');
                    result.Add(new TemplateItem(name, path, relative));
                }
                if (result.Count > 0)
                {
                    return result
                        .OrderBy(item => item.Name,
                            StringComparer.OrdinalIgnoreCase)
                        .ToList();
                }
            }
            return new List<TemplateItem>();
        }

        private sealed class TemplateItem
        {
            internal TemplateItem(string name, string path, string relativePath)
            {
                Name = name;
                Path = path;
                RelativePath = relativePath;
            }

            internal string Name { get; }
            internal string Path { get; }
            internal string RelativePath { get; }
        }
    }
}
