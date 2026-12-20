// Conservative AABB interval test over a direction box:
//   exists t >= 0 and d in [dmin, dmax] with origin + t*d inside B.
// Per axis, the reachable interval at t is [p+t*dmin, p+t*dmax], which
// intersects [bmin, bmax] iff t*dmax >= bmin-p and t*dmin <= bmax-p.
// Intersecting the resulting t intervals across x/y/z avoids trigonometry and
// handles horizontal/azimuth wraparound uniformly.
bool block_may_hit(vec3 origin, vec3 raw_min, vec3 raw_max,
                   vec3 dmin, vec3 dmax) {
    if (!(raw_min.x <= raw_max.x) || !(raw_min.y <= raw_max.y)
            || !(raw_min.z <= raw_max.z)) {
        // Empty/inverted group AABB or non-finite data: keep the block.
        return true;
    }
    vec3 bmin = raw_min - vec3(uniforms.c2_margin);
    vec3 bmax = raw_max + vec3(uniforms.c2_margin);
    float lower = 0.0;
    float upper = 1.0e30;
    for (int axis = 0; axis < 3; ++axis) {
        float p = origin[axis];
        float b0 = bmin[axis] - p;
        float b1 = bmax[axis] - p;
        float lo = dmin[axis];
        float hi = dmax[axis];
        if (isnan(lo) || isnan(hi) || isinf(lo) || isinf(hi)
                || isnan(b0) || isnan(b1) || isinf(b0) || isinf(b1)) {
            return true;
        }
        if (hi > 0.0) {
            lower = max(lower, b0 / hi);
        } else if (hi < 0.0) {
            upper = min(upper, b0 / hi);
        } else if (b0 > 0.0) {
            return false;
        }
        if (lo > 0.0) {
            upper = min(upper, b1 / lo);
        } else if (lo < 0.0) {
            lower = max(lower, b1 / lo);
        } else if (b1 < 0.0) {
            return false;
        }
        if (lower > upper) {
            return false;
        }
    }
    return true;
}
