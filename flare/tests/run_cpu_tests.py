"""Run only the small, single-threaded Flare CPU correctness suites in Rhino."""

import io
import json
import os
import sys
import time


HERE = os.path.dirname(os.path.abspath(__file__))
SUITES = (
    "test_reverse_glare.py",
    "test_batching.py",
    "test_reduction.py",
    "test_fingerprints.py",
    "test_time_axis.py",
    "test_events.py",
    "test_refine.py",
    "test_targeting.py",
    "test_target_groups.py",
    "test_triangle_groups.py",
    "test_culling_invariants.py",
    "test_target_preview.py",
    "test_target_bounds.py",
    "test_target_streaming.py",
    "test_target_cache.py",
    "test_native_acceptance.py",
    "test_phase4.py",
    "test_timing.py",
)


def main():
    for name in list(sys.modules):
        if (name in ("core", "contracts", "sampling", "cpu", "reduction",
                     "runtime", "preview", "fingerprints", "events", "results",
                     "workflow", "native", "gpu_runtime", "targeting", "timing") or
                name.startswith("flare")):
            del sys.modules[name]
    results = []
    failure = None
    started = time.time()
    for filename in SUITES:
        path = os.path.join(HERE, filename)
        suite_started = time.time()
        try:
            with io.open(path, "r", encoding="utf-8") as handle:
                source = handle.read()
            exec(compile(source, path, "exec"),
                 {"__file__": path, "__name__": "__main__"})
            results.append({"suite": filename, "status": "PASS",
                            "seconds": time.time() - suite_started})
        except Exception as error:
            results.append({"suite": filename, "status": "FAIL",
                            "error": str(error),
                            "seconds": time.time() - suite_started})
            failure = error
            break
    output = os.path.join(HERE, "suite_results.json")
    with io.open(output, "w", encoding="utf-8") as handle:
        handle.write(json.dumps({
            "scope": "small single-threaded correctness; not a performance benchmark",
            "suites": results,
            "elapsed_seconds": time.time() - started,
        }, indent=2, ensure_ascii=False))
    if failure is not None:
        raise failure
    print("All %d small CPU suites passed" % len(results))
    print(output)


main()
