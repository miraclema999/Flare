#extension GL_EXT_scalar_block_layout : require

struct Detector {
    vec3 position;
    vec3 axis;
    uint detector_id;
    uint padding;
};

struct TargetRay {
    vec3 origin;
    vec3 direction;
    uint ray_id;
    uint detector_index;
};

struct Material {
    uint kind;
    float value;
    uint padding0;
    uint padding1;
};

struct InstanceMetadata {
    uint material_offset;
    uint mesh_id;
    uint padding0;
    uint padding1;
};

struct NormalTransform {
    vec4 row0;
    vec4 row1;
    vec4 row2;
};

struct GpuPathRecord {
    vec3 escape_direction;
    float throughput;
    uint ray_id;
    uint status;
    uint hit_count;
    float first_hit_distance;
    uint accepted;
    uint padding;
};

// 1.0.1 OPT-5: accepted-only compact record (32 B, no status/accepted field).
struct GpuCompactRecord {
    vec3 escape_direction;
    float throughput;
    uint ray_id;
    uint hit_count;
    float first_hit_distance;
    uint padding;
};

const uint STATUS_ESCAPED = 0u;
const uint STATUS_MAX_BOUNCES = 1u;
const uint STATUS_BELOW_THRESHOLD = 2u;
const uint STATUS_INVALID_REFLECTION = 3u;

uint mix32(uint value) {
    value ^= value >> 16;
    value *= 0x7feb352du;
    value ^= value >> 15;
    value *= 0x846ca68bu;
    return value ^ (value >> 16);
}

float unit_interval(uint value) {
    return (float(value) + 0.5) * (1.0 / 4294967296.0);
}

vec3 sample_direction(Detector detector, uint sample_index, uint sample_count,
                      uint seed_low, uint seed_high) {
    uint detector_seed = mix32(seed_low ^ seed_high ^ detector.detector_id);
    float jitter_z = unit_interval(mix32(detector_seed ^ 0xA511E9B3u));
    float jitter_phi = unit_interval(mix32(detector_seed ^ 0x63D83595u));
    float z = fract((float(sample_index) + 0.5) / float(sample_count) + jitter_z);
    float phi_unit = fract(unit_interval(bitfieldReverse(sample_index)) + jitter_phi);
    float phi = 6.28318530717958647692 * phi_unit;
    float radius = sqrt(max(0.0, 1.0 - z * z));
    vec3 local = vec3(radius * cos(phi), radius * sin(phi), z);
    vec3 normal = normalize(detector.axis);
    vec3 helper = abs(normal.z) < 0.999 ? vec3(0, 0, 1) : vec3(1, 0, 0);
    vec3 tangent = normalize(cross(helper, normal));
    vec3 bitangent = cross(normal, tangent);
    return normalize(tangent * local.x + bitangent * local.y + normal * local.z);
}

vec3 transform_normal(vec3 value, NormalTransform transform) {
    return normalize(vec3(
        dot(transform.row0.xyz, value),
        dot(transform.row1.xyz, value),
        dot(transform.row2.xyz, value)));
}

float fresnel_single(float cosine, float index_of_refraction) {
    float sin_i_squared = max(0.0, 1.0 - cosine * cosine);
    float sin_t_squared = sin_i_squared / (index_of_refraction * index_of_refraction);
    if (sin_t_squared >= 1.0) return 1.0;
    float cos_t = sqrt(1.0 - sin_t_squared);
    float perpendicular = (cosine - index_of_refraction * cos_t)
        / (cosine + index_of_refraction * cos_t);
    float parallel = (index_of_refraction * cosine - cos_t)
        / (index_of_refraction * cosine + cos_t);
    return clamp(0.5 * (perpendicular * perpendicular + parallel * parallel), 0.0, 1.0);
}

float material_reflectance(Material material, float cosine) {
    cosine = clamp(abs(cosine), 0.0, 1.0);
    if (material.kind == 0u) return material.value;
    // 1.7.2: Schlick coated glass; material.value is F0 in [0,1].
    if (material.kind == 5u) {
        float one_minus = 1.0 - cosine;
        float pow5 = one_minus * one_minus * one_minus * one_minus * one_minus;
        return material.value + (1.0 - material.value) * pow5;
    }
    float single = fresnel_single(cosine, material.value);
    return material.kind == 2u ? 2.0 * single / (1.0 + single) : single;
}
