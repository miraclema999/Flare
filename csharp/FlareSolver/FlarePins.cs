using System;
using Grasshopper.Kernel;

namespace FlareSolver
{
    /// <summary>
    /// Makes every Flare pin display its full name regardless of Grasshopper's
    /// "Draw full names" setting: the nickname is set equal to the name, so
    /// both display modes show the same text.
    /// </summary>
    internal static class FlarePins
    {
        internal static void UseFullNames(GH_Component component)
        {
            if (component == null)
            {
                return;
            }
            foreach (var parameter in component.Params.Input)
            {
                if (parameter != null)
                {
                    parameter.NickName = parameter.Name;
                }
            }
            foreach (var parameter in component.Params.Output)
            {
                if (parameter != null)
                {
                    parameter.NickName = parameter.Name;
                }
            }
        }
    }
}
