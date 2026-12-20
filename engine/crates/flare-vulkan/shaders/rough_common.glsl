#extension GL_EXT_scalar_block_layout : require

// 1.0.0 rough-surface pipeline: shared structs and GGX micro-facet math.
// The formulas mirror flare-core/src/ggx.rs exactly (the CPU reference and the
// 10_01 §6 unit table), so a GPU result can be compared against the CPU oracle.

struct RoughDetector {
    vec3 position;
    vec3 eye;
    vec3 axis;
    uint padding;
};

struct RoughTri {
    vec4 centroid_area;   // xyz = centroid, w = area (m^2)
    vec3 normal;          // geometric normal (unit, either side)
    uint face;            // original face id (C battery)
    vec3 tangent;         // brush frame at angle 0 (host precomputed)
    uint material;        // index into RoughMat
    vec3 bitangent;       // cross(normal, tangent)
    uint triangle;        // flattened triangle index (debug / per-triangle output)
};

struct RoughMat {
    vec4 params0;         // f0, alpha_x, alpha_y, rho_d
    vec4 params1;         // is_aniso, 0, 0, 0
};

struct RoughSun {
    vec3 direction;
    float dni_lux;
    float dni_w_m2;
    vec3 padding;
};

struct RoughMoment {
    uvec2 slot;           // detector, time
    vec4 moments;         // m0, m1, m2, m3
    vec2 irradiance_pad;  // i_refl, 0
};

const float ROUGH_PI = 3.14159265358979323846;
const int VOGEL_SAMPLES = 19;

// 19-point Vogel kernel: rho_k = sqrt((k + 0.5) / 19), phi_k = k * golden angle.
const float VOGEL_RHO[19] = float[](
    0.162221421, 0.280975743, 0.362738125, 0.429197538, 0.486664263,
    0.538027587, 0.584897652, 0.628280862, 0.668856054, 0.707106781,
    0.743391942, 0.777986605, 0.811107106, 0.842927230, 0.873589088,
    0.903210647, 0.931891116, 0.959714870, 0.986754382);
const float VOGEL_COS[19] = float[](
    1.000000000, -0.737368878, 0.087425725, 0.608438861, -0.984713485,
    0.843755295, -0.259604305, -0.460907025, 0.939321296, -0.924345556,
    0.423845995, 0.299283864, -0.865211210, 0.976675774, -0.575129429,
    -0.128510690, 0.764648995, -0.999146054, 0.708829414);
const float VOGEL_SIN[19] = float[](
    0.000000000, 0.675490294, -0.996171041, 0.793600751, -0.174181950,
    -0.536728053, 0.965715074, -0.887448429, 0.343038631, 0.381556408,
    -0.905734273, 0.954164120, -0.501407581, -0.214719429, 0.818062430,
    -0.991708124, 0.644446983, 0.041317826, -0.705379941);

// 1.0.1 adaptive kernel (OPT-1): seven-point Vogel table for
// `0.015 <= min(ax, ay) < 0.04`.
const int VOGEL7_SAMPLES = 7;
const float VOGEL7_RHO[7] = float[](
    0.267261242, 0.462910050, 0.597614305, 0.707106781,
    0.801783726, 0.886405260, 0.963624112);
const float VOGEL7_COS[7] = float[](
    1.000000000, -0.737368878, 0.087425725, 0.608438861,
    -0.984713485, 0.843755295, -0.259604305);
const float VOGEL7_SIN[7] = float[](
    0.000000000, 0.675490294, -0.996171041, 0.793600751,
    -0.174181950, -0.536728053, 0.965715074);

float rough_dot(vec3 a, vec3 b) { return dot(a, b); }

// Deterministic tangent frame, identical to ggx::tangent_basis.
void rough_frame(vec3 normal, float angle_radians, out vec3 t, out vec3 b) {
    vec3 n = normalize(normal);
    vec3 t0;
    if (abs(n.z) < 0.999) {
        t0 = normalize(cross(vec3(0.0, 0.0, 1.0), n));
    } else {
        t0 = normalize(vec3(1.0 - n.x * n.x, -n.x * n.y, -n.x * n.z));
    }
    vec3 b0 = cross(n, t0);
    float c = cos(angle_radians);
    float s = sin(angle_radians);
    t = c * t0 + s * b0;
    b = -s * t0 + c * b0;
}

float rough_distribution(vec3 h, vec3 t, vec3 b, vec3 n, float ax, float ay) {
    float term = pow(dot(h, t) / ax, 2.0) + pow(dot(h, b) / ay, 2.0) + pow(dot(h, n), 2.0);
    float denominator = ROUGH_PI * ax * ay * term * term;
    if (!(denominator > 0.0)) {
        return 0.0;
    }
    return 1.0 / denominator;
}

float rough_fresnel(vec3 v, vec3 h, float f0) {
    float cosine = max(dot(v, h), 0.0);
    return f0 + (1.0 - f0) * pow(1.0 - cosine, 5.0);
}

float rough_lambda(vec3 w, vec3 t, vec3 b, vec3 n, float ax, float ay) {
    float cosine = dot(w, n);
    if (abs(cosine) <= 1.0e-6) {
        return 1.0e30;
    }
    float numerator = ax * ax * pow(dot(w, t), 2.0) + ay * ay * pow(dot(w, b), 2.0);
    return (-1.0 + sqrt(1.0 + numerator / (cosine * cosine))) * 0.5;
}

// Micro-facet BRDF f_r(v, s) including the diffuse residue.
float rough_brdf(vec3 v, vec3 s, vec3 n, vec3 t, vec3 b, vec4 params) {
    float f0 = params.x;
    float ax = params.y;
    float ay = params.z;
    float rho_d = params.w;
    float cosine_v = dot(n, v);
    float cosine_s = dot(n, s);
    if (cosine_v <= 1.0e-6 || cosine_s <= 1.0e-6) {
        return 0.0;
    }
    vec3 h = normalize(v + s);
    float d = rough_distribution(h, t, b, n, ax, ay);
    float f = rough_fresnel(v, h, f0);
    float lv = rough_lambda(v, t, b, n, ax, ay);
    float ls = rough_lambda(s, t, b, n, ax, ay);
    if (lv > 1.0e29 || ls > 1.0e29) {
        return rho_d / ROUGH_PI;
    }
    float g2 = 1.0 / (1.0 + lv + ls);
    float specular = d * f * g2 / (4.0 * cosine_v * cosine_s);
    if (!(specular < 1.0e30)) {
        return rho_d / ROUGH_PI;
    }
    return specular + rho_d / ROUGH_PI;
}

// Mean effective BRDF over the 19-point solar disk at sun direction s0.
float rough_vogel_mean(vec3 v, vec3 s0, vec3 n, vec3 t, vec3 b, vec4 params,
                       float radius) {
    vec3 sun = normalize(s0);
    vec3 up = abs(sun.z) < 0.99 ? vec3(0.0, 0.0, 1.0) : vec3(1.0, 0.0, 0.0);
    vec3 u = normalize(cross(up, sun));
    vec3 w = cross(sun, u);
    float total = 0.0;
    for (int k = 0; k < VOGEL_SAMPLES; ++k) {
        float rho = radius * VOGEL_RHO[k];
        float cp = VOGEL_COS[k];
        float sp = VOGEL_SIN[k];
        vec3 direction = normalize(cos(rho) * sun + sin(rho) * (cp * u + sp * w));
        total += rough_brdf(v, direction, n, t, b, params) * max(0.0, dot(n, direction));
    }
    return total / float(VOGEL_SAMPLES);
}

// 1.0.1 seven-point variant for semi-polished metals.
float rough_vogel_mean7(vec3 v, vec3 s0, vec3 n, vec3 t, vec3 b, vec4 params,
                        float radius) {
    vec3 sun = normalize(s0);
    vec3 up = abs(sun.z) < 0.99 ? vec3(0.0, 0.0, 1.0) : vec3(1.0, 0.0, 0.0);
    vec3 u = normalize(cross(up, sun));
    vec3 w = cross(sun, u);
    float total = 0.0;
    for (int k = 0; k < VOGEL7_SAMPLES; ++k) {
        float rho = radius * VOGEL7_RHO[k];
        vec3 direction = normalize(cos(rho) * sun
            + sin(rho) * (VOGEL7_COS[k] * u + VOGEL7_SIN[k] * w));
        total += rough_brdf(v, direction, n, t, b, params)
            * max(0.0, dot(n, direction));
    }
    return total / float(VOGEL7_SAMPLES);
}

// Precompute the 19 disk directions once per instant: they depend only on the
// sun and the solar radius, never on the triangle (T3: ~1,800 triangles per
// cell would otherwise rebuild them 1,800 times).
void rough_vogel_directions(vec3 s0, float radius,
                            out vec3 directions[VOGEL_SAMPLES]) {
    vec3 sun = normalize(s0);
    vec3 up = abs(sun.z) < 0.99 ? vec3(0.0, 0.0, 1.0) : vec3(1.0, 0.0, 0.0);
    vec3 u = normalize(cross(up, sun));
    vec3 w = cross(sun, u);
    for (int k = 0; k < VOGEL_SAMPLES; ++k) {
        float rho = radius * VOGEL_RHO[k];
        directions[k] = normalize(cos(rho) * sun
            + sin(rho) * (VOGEL_COS[k] * u + VOGEL_SIN[k] * w));
    }
}

// f_r with the view-side cosine and Smith Lambda precomputed per triangle.
float rough_brdf_precomputed(vec3 v, vec3 s, vec3 n, vec3 t, vec3 b,
                             vec4 params, float cosine_v, float lambda_v) {
    float cosine_s = dot(n, s);
    if (cosine_v <= 1.0e-6 || cosine_s <= 1.0e-6) {
        return 0.0;
    }
    vec3 h = normalize(v + s);
    float d = rough_distribution(h, t, b, n, params.y, params.z);
    float f = rough_fresnel(v, h, params.x);
    float ls = rough_lambda(s, t, b, n, params.y, params.z);
    if (lambda_v > 1.0e29 || ls > 1.0e29) {
        return params.w / ROUGH_PI;
    }
    float g2 = 1.0 / (1.0 + lambda_v + ls);
    float specular = d * f * g2 / (4.0 * cosine_v * cosine_s);
    if (!(specular < 1.0e30)) {
        return params.w / ROUGH_PI;
    }
    return specular + params.w / ROUGH_PI;
}

// CIE 146 weights for one angle (theta clamped to 0.1, out of domain -> zero).
vec4 rough_cie_weights(float theta_degrees) {
    if (!(theta_degrees < 100.0)) {
        return vec4(0.0);
    }
    float theta = max(theta_degrees, 0.1);
    return vec4(10.0 / (theta * theta * theta), 5.0 / (theta * theta),
                0.1 / theta, 0.0025);
}

// Lv from the four linear moments (age in years, p = pigmentation).
float rough_lv_from_moments(vec4 moments, float age, float p) {
    float ageing = 1.0 + pow(age / 62.5, 4.0);
    return moments.x + (moments.y + p * moments.z) * ageing + p * moments.w;
}

// C battery code from a per-triangle veiling luminance at 60 years / p = 0.5.
uint rough_severity_code(float lv) {
    if (lv > 500.0) {
        return 3u;
    }
    if (lv > 100.0) {
        return 2u;
    }
    if (lv > 10.0) {
        return 1u;
    }
    return 0u;
}
