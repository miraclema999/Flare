using System;
using Grasshopper.Kernel.Data;
using Grasshopper.Kernel.Types;

namespace FlareSolver
{
    /// <summary>
    /// Tree/flat presentation of the annual qualified-segment table. When
    /// targetSegments is false the old flat list is kept in one branch;
    /// when true every Annual Basis target row gets its own branch.
    /// </summary>
    internal sealed class SegmentTrees
    {
        internal GH_Structure<GH_String> Targets = new GH_Structure<GH_String>();
        internal GH_Structure<GH_String> Types = new GH_Structure<GH_String>();
        internal GH_Structure<GH_String> Starts = new GH_Structure<GH_String>();
        internal GH_Structure<GH_String> Ends = new GH_Structure<GH_String>();
        internal GH_Structure<GH_Number> Minutes = new GH_Structure<GH_Number>();
        internal GH_Structure<GH_String> StartAt = new GH_Structure<GH_String>();
        internal GH_Structure<GH_String> EndAt = new GH_Structure<GH_String>();

        internal static SegmentTrees Build(AnnualBatteryData data,
            SegmentTable table, bool targetSegments)
        {
            var trees = new SegmentTrees();
            if (!data.IncludeSegments || table == null || table.Targets.Length == 0)
            {
                if (targetSegments && data.Groups != null)
                {
                    for (var group = 0; group < data.Groups.Count; group++)
                    {
                        var path = new GH_Path(group);
                        trees.Targets.EnsurePath(path);
                        trees.Types.EnsurePath(path);
                        trees.Starts.EnsurePath(path);
                        trees.Ends.EnsurePath(path);
                        trees.Minutes.EnsurePath(path);
                        trees.StartAt.EnsurePath(path);
                        trees.EndAt.EnsurePath(path);
                    }
                }
                return trees;
            }
            if (!targetSegments)
            {
                var path = new GH_Path(0);
                for (var index = 0; index < table.Targets.Length; index++)
                {
                    trees.Targets.Append(new GH_String(table.Targets[index]), path);
                    trees.Types.Append(new GH_String(table.Types[index]), path);
                    trees.Starts.Append(new GH_String(table.Starts[index]), path);
                    trees.Ends.Append(new GH_String(table.Ends[index]), path);
                    trees.Minutes.Append(new GH_Number(table.Minutes[index]), path);
                    trees.StartAt.Append(new GH_String(table.StartAt[index]), path);
                    trees.EndAt.Append(new GH_String(table.EndAt[index]), path);
                }
                return trees;
            }
            var count = data.Groups != null ? data.Groups.Count : 0;
            for (var group = 0; group < count; group++)
            {
                var path = new GH_Path(group);
                trees.Targets.EnsurePath(path);
                trees.Types.EnsurePath(path);
                trees.Starts.EnsurePath(path);
                trees.Ends.EnsurePath(path);
                trees.Minutes.EnsurePath(path);
                trees.StartAt.EnsurePath(path);
                trees.EndAt.EnsurePath(path);
            }
            for (var index = 0; index < table.Targets.Length; index++)
            {
                var group = table.Groups.Length == table.Targets.Length
                    ? table.Groups[index] : 0;
                var path = new GH_Path(group);
                trees.Targets.Append(new GH_String(table.Targets[index]), path);
                trees.Types.Append(new GH_String(table.Types[index]), path);
                trees.Starts.Append(new GH_String(table.Starts[index]), path);
                trees.Ends.Append(new GH_String(table.Ends[index]), path);
                trees.Minutes.Append(new GH_Number(table.Minutes[index]), path);
                trees.StartAt.Append(new GH_String(table.StartAt[index]), path);
                trees.EndAt.Append(new GH_String(table.EndAt[index]), path);
            }
            return trees;
        }
    }
}
