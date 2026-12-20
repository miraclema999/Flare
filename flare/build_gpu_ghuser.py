"""Build the self-contained Flare GPU GH Python 3 user object inside Rhino."""

import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import build_ghuser as base


NAME = "Flare Reverse Glare GPU"
NICK = "FlareRevGlareGPU"
INPUTS = (base.INPUTS[:-1] + [
    ("engine_", "item", False,
     "Optional _flare_engine.v4.cp39-win_amd64.pyd path or containing directory. Default: Flare dist/UserObjects."),
] + base.INPUTS[-1:])


base.build(
    component="gpu_component",
    name=NAME,
    nick=NICK,
    subcategory="GPU",
    inputs=INPUTS,
    outputs=base.OUTPUTS,
)
