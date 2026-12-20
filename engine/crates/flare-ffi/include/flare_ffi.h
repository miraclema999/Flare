#ifndef FLARE_FFI_H
#define FLARE_FFI_H

#include <stdint.h>
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* ABI 4 (flare-ffi 1.7.1): every function returns 0 on success, 1 on rejected
 * input/engine error, 2 on a Rust panic caught at the boundary. On non-zero,
 * call flare_last_error() for a UTF-8 description valid until the next failure
 * on the same thread. Handles are opaque and owned by the caller; each one is
 * released exactly once with its matching flare_*_release.
 *
 * 1.7.1 adds only new entry points: explicit-date catalogs, true solar time,
 * flare_annual_with_standard and flare_disability_glare_v2. The existing
 * structures and flare_annual / flare_disability_glare keep their ABI 4 layout.
 *
 * The Vulkan device and pipelines are process-wide singletons, so committing
 * scenes or solving never rebuilds the instance. */

uint32_t flare_ffi_abi(void);
const char *flare_last_error(void);
int32_t flare_version_string(uint8_t *out_bytes, size_t out_capacity,
                             size_t *out_written);

/* --- Solar catalog ------------------------------------------------------ */
int32_t flare_catalog_create(
    int32_t year, double latitude, double longitude, double timezone,
    const uint32_t *months, size_t months_len,
    const uint32_t *days, size_t days_len,
    const uint32_t *hours, size_t hours_len,
    double min_altitude, double time_step_minutes,
    void **out_handle);
int32_t flare_catalog_count(const void *handle, uint32_t *out_count);
/* 1.7.1: explicit (month, day) pairs instead of a months x days product. */
int32_t flare_catalog_create_with_dates(
    int32_t year, double latitude, double longitude, double timezone,
    const uint32_t *months, const uint32_t *days, size_t dates_len,
    const uint32_t *hours, size_t hours_len,
    double min_altitude, double time_step_minutes,
    void **out_handle);
/* 1.10.0: independent apparent-solar-time catalog sub-interface ABI 1. */
uint32_t flare_apparent_catalog_abi(void);
int32_t flare_catalog_create_apparent_v1(
    int32_t year, double latitude, double longitude, double timezone,
    const uint32_t *months, const uint32_t *days, size_t dates_len,
    const uint32_t *hours, size_t hours_len,
    double min_altitude, double time_step_minutes,
    void **out_handle);
/* 1.7.1: true solar time (AT) of one sample, hours within [0, 24). */
int32_t flare_catalog_true_solar_hour(const void *handle, uint32_t index,
                                      double *out_hour);
/* 1.7.1: true solar time of an arbitrary local standard instant. */
int32_t flare_true_solar_hour(int32_t year, uint32_t month, uint32_t day,
                              double seconds_of_day, double longitude,
                              double timezone, double *out_hour);
/* 80 bytes per sample: [year, month, day, hour] u32 + 8 f64. */
int32_t flare_catalog_samples(const void *handle, uint8_t *out_bytes,
                              size_t out_capacity, size_t *out_written);
/* Approximate resident bytes (samples + sky grid). */
int32_t flare_catalog_memory_bytes(const void *handle, uint64_t *out_bytes);
void flare_catalog_release(void *handle);

/* --- Scene -------------------------------------------------------------- */
/* ABI 3 material. model: 0 = constant, 1 = fresnel_single, 2 = fresnel_plate,
 * 3 = ggx (roughness_x = alpha), 4 = ggx_aniso (roughness_x = ax,
 * roughness_y = ay, aniso_angle_deg = brush angle),
 * 5 = fresnel_schlick (value = normal reflectance F0 in [0,1]). ggx/ggx_aniso also carry
 * the diffuse residue diffuse_rho; energy conservation requires value +
 * diffuse_rho <= 1. Rough triangles are committed as reflectance-0 blockers in
 * the specular BVH and evaluated by the GPU GGX passes instead. */
typedef struct FlareMaterialV3 {
    uint32_t model;
    uint32_t _pad;
    double value;
    double roughness_x;
    double roughness_y;
    double aniso_angle_deg;
    double diffuse_rho;
} FlareMaterialV3;

/* Flat SceneData. The ABI derives `triangle_faces` (identity: a hit reports
 * its triangle index) and one identity instance per mesh range, exactly like
 * flare/native.py's pack_scene, so both front-ends commit the same scene. */
typedef struct FlareSceneDesc {
    const float *vertices;            /* 3 f32 per vertex */
    size_t vertex_count;
    const uint32_t *triangles;        /* 3 u32 per triangle */
    size_t triangle_count;
    const uint32_t *triangle_materials; /* one index per triangle */
    const uint32_t *source_faces;     /* (mesh, face) per triangle */
    const uint32_t *mesh_ranges;      /* (first_triangle, count) per mesh */
    size_t mesh_count;
    const uint32_t *face_offsets;     /* one first-face offset per mesh */
    const FlareMaterialV3 *materials;
    size_t material_count;
    float tolerance;
    float epsilon;
} FlareSceneDesc;

int32_t flare_scene_create(const FlareSceneDesc *desc, void **out_handle);
int32_t flare_scene_counts(const void *handle,
                           uint64_t *out_vertices, uint64_t *out_triangles,
                           uint64_t *out_meshes, uint64_t *out_materials);
void flare_scene_release(void *handle);

/* --- Solve -------------------------------------------------------------- */
/* 0 continues, non-zero cancels. Called once per detector chunk and at the
 * coarse-trace boundaries; C# implements its own 80 ms throttle. */
typedef int32_t (*FlareCancelFn)(void *user);

typedef struct FlareDetector {
    double position[3];  /* detection point */
    double axis[3];      /* hemisphere normal: coarse sampling and culling */
    double eye[3];       /* gaze forward: theta and driver view angles */
    uint32_t detector_id;
    uint32_t target_type; /* 0 window, 1 driver */
} FlareDetector;

typedef struct FlareSolveParams {
    double solar_disk_degrees;
    double time_step_minutes;
    double max_distance;       /* 0 disables the distance cutoff */
    uint32_t retain_candidates; /* 0 stream, 1 retain all, 2 retain up to 10M */
    uint32_t chunk_detectors;
    uint32_t max_bounces;
    float min_throughput;
    uint32_t batch_rays;
    uint32_t coarse_samples;   /* prepare_scene samples per detector, 64 */
    uint64_t coarse_seed;
    uint8_t enable_ggx;      /* 0 = 0.9.0 specular only (default), 1 = + GGX */
    uint8_t _pad_ggx[7];
    FlareCancelFn cancel;      /* may be NULL */
    void *cancel_user;
    uint32_t vram_budget_mb;   /* ABI 4: 0 = automatic device tier */
    uint8_t summary_only;      /* ABI 4: 0 = Full, 1 = O(D) Summary */
    uint8_t _pad_v4[3];        /* sizeof(FlareSolveParams) = 88 */
} FlareSolveParams;

typedef struct FlareSolveStats {
    uint64_t candidates;
    uint64_t accepted;
    uint64_t sequence_rejected;
    uint64_t status_counts[4];
    uint64_t chunks;
    uint64_t detectors;
    uint64_t detectors_skipped;
    double max_angle_error;
    double cull_seconds;
    double build_seconds;
    double upload_seconds;
    double acceleration_seconds;
    double tracing_seconds;
    double readback_seconds;
    double assemble_seconds;
    double total_seconds;
    uint64_t group_count;
    uint64_t sequence_count;
    double prepare_seconds;
    /* 1.0.0 rough track */
    uint32_t rough_face_count;
    uint32_t _rough_pad;
    uint64_t rough_moment_count;
    double rough_vis_seconds;
    double rough_shadow_seconds;
    double rough_reduce_seconds;
} FlareSolveStats;

/* 1.4.1 additive timings: target-ray build, CPU ingest and acceptance seconds.
 * `FlareSolveStats` and the ABI version are unchanged. */
typedef struct FlareSolveTimingDetail {
    double target_build_seconds;
    double ingest_seconds;
    double accept_seconds;
} FlareSolveTimingDetail;

/* Runs prepare_scene (plane registry + coarse sequences) and solve_glare over
 * the committed scene, and returns candidate and event handles. */
int32_t flare_prepare_and_solve(
    const void *scene, const void *catalog,
    const FlareDetector *detectors, size_t detector_count,
    const FlareSolveParams *params,
    void **out_candidates, void **out_events, FlareSolveStats *out_stats);
/* 1.10.0: optional per-detector receiver normals (flat 3*n, count 0 or n). */
int32_t flare_prepare_and_solve_v2(
    const void *scene, const void *catalog,
    const FlareDetector *detectors, size_t detector_count,
    const double *receiver_normals, size_t receiver_normal_count,
    const FlareSolveParams *params,
    void **out_candidates, void **out_events, FlareSolveStats *out_stats);

/* 1.11.0: independent adaptive options; NULL or max_rounds=0 is disabled. */
typedef struct FlareAdaptiveOptionsV1 {
    uint32_t struct_size;
    uint32_t max_rounds;             /* 0..4 */
    uint64_t max_supplemental_rays;
    uint64_t max_sequences;
    double small_face_omega_ratio;
} FlareAdaptiveOptionsV1;
uint32_t flare_adaptive_sampling_abi(void); /* returns 1 */
int32_t flare_prepare_and_solve_v3(
    const void *scene, const void *catalog,
    const FlareDetector *detectors, size_t detector_count,
    const double *receiver_normals, size_t receiver_normal_count,
    const FlareSolveParams *params,
    const FlareAdaptiveOptionsV1 *adaptive,
    void **out_candidates, void **out_events, FlareSolveStats *out_stats);
/* 1.12.4 supplement six: per-solve GPU mixed-cull request (1 = mixed,
 * 0 = default auto; explicit FLARE_GPU_CULL_ALGO still overrides). */
int32_t flare_prepare_and_solve_v4(
    const void *scene, const void *catalog,
    const FlareDetector *detectors, size_t detector_count,
    const double *receiver_normals, size_t receiver_normal_count,
    const FlareSolveParams *params,
    const FlareAdaptiveOptionsV1 *adaptive,
    uint32_t mixed_cull,
    void **out_candidates, void **out_events, FlareSolveStats *out_stats);

int32_t flare_candidate_count(const void *handle, uint64_t *out_count);
int32_t flare_candidate_retained(const void *handle, uint32_t *out_retained);
void flare_candidate_release(void *handle);

int32_t flare_event_count(const void *handle, uint64_t *out_count);
int32_t flare_events_timing(const void *handle, FlareSolveTimingDetail *out_timing);
/* 1.12.1 additive: bitmask of FlareSolveStats fields actually collected.
 * A clear bit means the field is a placeholder, not a measured zero. */
#define FLARE_STAT_STATUS_COUNTS 1u
#define FLARE_STAT_SEQUENCE_REJECTED 2u
#define FLARE_STAT_MAX_ANGLE_ERROR 4u
int32_t flare_events_stats_availability_v1(const void *handle, uint32_t *out_mask);
int32_t flare_event_info(const void *handle, uint32_t *out_detectors,
                         uint32_t *out_times, double *out_time_step_minutes);
/* Resident bytes of the event store / retained candidate columns. */
int32_t flare_event_memory_bytes(const void *handle, uint64_t *out_bytes);
int32_t flare_candidate_memory_bytes(const void *handle, uint64_t *out_bytes);
void flare_event_release(void *handle);

/* One HOY-detail row. Faces and visible distances need a path re-trace and
 * are not part of this projection. */
typedef struct FlareDetailEvent {
    uint32_t detector;
    uint32_t sequence;
    uint32_t time;
    uint32_t severity; /* 0 acceptable, 1 slight, 2 strong */
    float luminance;
    float theta;
} FlareDetailEvent;

/* Top rows for one detector at the requested HOYs; `out = NULL` first. */
int32_t flare_event_details(const void *events, const void *catalog,
                            uint32_t detector, const double *hoys,
                            size_t hoy_count, size_t top_n,
                            FlareDetailEvent *out, size_t capacity,
                            size_t *out_count);

/* --- Track 2 batteries -------------------------------------------------- */
/* A: one detector's minutes. dense = 0 keeps only minutes with events. */
typedef struct FlareMinuteRow {
    uint32_t time;      /* catalog index */
    uint32_t count;
    float max_b;
    uint32_t severity;  /* representative row: 0 acceptable, 1 slight, 2 strong */
    float theta;
} FlareMinuteRow;
int32_t flare_minute_series(const void *events, const void *catalog,
                            uint32_t detector, uint32_t dense,
                            FlareMinuteRow *out, size_t capacity,
                            size_t *out_count);

/* 1.12.4 supplement: per-minute S1/S2/S3/S4 Window compliance series for one
 * detector. standard: 1=S1, 2=S2, 3=S3, 4=S4 Window. params/model are used
 * only for standard 4; scene is required only when exempt_direct_sun is set.
 * Read-time only (does not change Solver results or speed). */
typedef struct FlareMinuteStandardRow {
    uint32_t time;
    uint32_t code;
    uint32_t flags;
    uint32_t reserved;
    double value;       /* S4 per-minute veiling luminance Lv (cd/m2); 0 for S1-S3 */
} FlareMinuteStandardRow;
int32_t flare_minute_standard_series(const void *events, const void *catalog,
                                     const void *scene, uint32_t detector,
                                     uint32_t standard,
                                     const struct FlareDisabilityParams *params,
                                     uint32_t model,
                                     FlareMinuteStandardRow *out,
                                     size_t capacity, size_t *out_count);

/* B: peak reflected luminance per original face (or triangle) at one instant. */
typedef struct FlareFaceValue {
    uint32_t face;
    float max_b;
} FlareFaceValue;
int32_t flare_face_luminance(const void *events, const void *catalog,
                             const void *scene, uint32_t detector,
                             uint32_t time_index, uint32_t per_triangle,
                             FlareFaceValue *out, size_t capacity,
                             size_t *out_count);

/* C: dense per-face worst severity from the solve-time acceptance.
 * detector = UINT32_MAX takes the worst over all detectors; mode 0 keeps all,
 * 1 keeps slight+strong, 2 keeps strong only. */
int32_t flare_face_severity(const void *events, uint32_t detector, uint32_t mode,
                            uint8_t *out, size_t capacity,
                            size_t *out_faces, uint32_t *out_face_count);

/* HOY detail paths: top rows plus hit faces and preview points. */
typedef struct FlareDetailPathRow {
    uint32_t time;
    uint32_t sequence;
    uint32_t severity;
    float luminance;
    float theta;
    float distance;
    uint32_t face_offset;   /* into the faces buffer, 2 u32 per face */
    uint32_t face_count;
    uint32_t point_offset;  /* into the points buffer, 3 f64 per point */
    uint32_t point_count;   /* 0 when the row has no preview */
} FlareDetailPathRow;
int32_t flare_event_detail_paths(
    const void *events, const void *catalog, const void *scene,
    uint32_t detector, const double *hoys, size_t hoy_count,
    size_t top_n, size_t preview_limit,
    FlareDetailPathRow *rows, size_t row_capacity,
    uint32_t *faces, size_t face_capacity,
    double *points, size_t point_capacity,
    size_t *out_rows, size_t *out_face_total, size_t *out_point_total);

/* Re-accept retained candidates for another solar disk (no trace). Returns an
 * error when the candidates were streamed (retain_candidates = 0). */
int32_t flare_build_event_store(const void *candidates, const void *catalog,
                                double solar_disk_degrees, void **out_handle);

/* --- Annual / HOY readers (two stage) ----------------------------------- */
/* Pass `out = NULL` first: `*out_segments` / `*out_rows` receives the required
 * row count. Detector arrays are sized by the event handle's detector count. */
typedef struct FlareAnnualBuffers {
    double *total_minutes;
    double *slight_minutes;
    double *strong_minutes;
    double *rule_qualified_minutes;
    float *max_b;
    uint32_t *target_types;
    uint32_t *over30_counts;
    double *max_continuous_minutes;
    uint8_t *prohibited;
    uint32_t *segment_targets; /* detector index per segment row */
    int64_t *segment_starts;   /* microseconds since 1 January 00:00 */
    int64_t *segment_ends;
    double *segment_minutes;
} FlareAnnualBuffers;

/* Detector arrays are detector_count long; target arrays (target_types,
 * over30_counts, max_continuous_minutes, prohibited) are group_count long and
 * indexed by the sorted unique target id. `detector_group_indices[d]` is the
 * group of detector d; NULL means one group per detector and group_count must
 * then be detector_count (the pre-0.9 behaviour, bit identical). */

int32_t flare_annual(const void *events, const void *catalog,
                     const uint32_t *detector_group_indices,
                     uint32_t group_count,
                     const uint8_t *group_target_types,
                     uint32_t include_segments,
                     FlareAnnualBuffers *out, size_t segment_capacity,
                     size_t *out_segments);

/* 1.7.3: one detector's native 100% geometry aggregate. Float fields are NaN
 * when the selected stride leaves no event; counts / max_n_panels are 0.
 * `s3_road_fail` is only set for driver targets. */
typedef struct FlareDetectorGeomMetricsV1 {
    uint64_t event_count;
    uint64_t two_bounce_event_count;
    uint64_t neg_elev_event_count;
    double   min_dist_m;
    double   mean_f_fill;
    double   mean_log10_omega_ratio;
    double   min_theta_view_deg;
    double   mean_theta_elev_deg;
    double   min_theta_elev_deg;
    double   min_theta_sun_deg;
    uint32_t max_n_panels;
    uint32_t _pad0;
    double   s3_max_lspec_cdm2;
    double   s3_noexempt_max_daily_min;
    double   s3_noexempt_annual_hr;
    uint8_t  s3_road_fail;
    uint8_t  s3_noexempt_pass;
    uint8_t  _pad1[6];
} FlareDetectorGeomMetricsV1;

/* Full (summary_only == false) stores only. `target_types` is detector_count
 * bytes. out == NULL returns the row count without computing the metrics.
 * time_stride keeps catalog indices divisible by the value (>= 1). */
int32_t flare_read_detector_geometry_metrics(
    const void *events, const void *catalog, const uint8_t *target_types,
    uint32_t time_stride, FlareDetectorGeomMetricsV1 *out,
    size_t capacity, size_t *out_count);

/* 1.7.1: Annual with a compliance standard (0 = legacy, 1 = CN_National,
 * 2 = CN_Shanghai_2024, 3 = DE_LAI) plus per-target duration extras. */
typedef struct FlareAnnualStandardBuffers {
    double *max_daily_minutes; /* one per target: worst single-day union */
    double *annual_hours;      /* one per target: yearly union / 60 */
} FlareAnnualStandardBuffers;

int32_t flare_annual_with_standard(
    const void *events, const void *catalog,
    const uint32_t *detector_group_indices, uint32_t group_count,
    const uint8_t *group_target_types, uint32_t standard,
    uint32_t include_segments, FlareAnnualBuffers *out,
    size_t segment_capacity, size_t *out_segments,
    FlareAnnualStandardBuffers *extras);

/* 1.7.3: same reader over catalog indices divisible by time_stride; every
 * duration uses catalog_step * time_stride. stride 1 is bit-identical. */
int32_t flare_annual_with_standard_strided(
    const void *events, const void *catalog,
    const uint32_t *detector_group_indices, uint32_t group_count,
    const uint8_t *group_target_types, uint32_t standard,
    uint32_t include_segments, FlareAnnualBuffers *out,
    size_t segment_capacity, size_t *out_segments,
    FlareAnnualStandardBuffers *extras, uint32_t time_stride);

/* --- CIE 146:2002 disability glare (ABI 2) ------------------------------ */
typedef struct FlareDisabilityParams {
    double age;                /* observer age in years, default 60 */
    double pigmentation_p;     /* CIE 146 eye pigmentation, 0..1.2, default 0.5 */
    double lv_threshold;       /* veiling luminance limit, cd/m^2, default 500 */
    double adaptation_lb;      /* resolved background luminance, > 0 */
    uint8_t exempt_direct_sun; /* 0 = off (default), 1 = direct-sun exemption */
    uint8_t _pad[7];
} FlareDisabilityParams;

typedef struct FlareDisabilityBuffers {
    double *max_lv;            /* cd/m^2, one per detector */
    double *max_ti;            /* percent, one per detector */
    double *peak_irradiance;   /* W/m^2, one per detector */
    double *exceeded_minutes;  /* minutes */
    double *exceeded_pct;      /* percent of the catalog daytime minutes */
    double *exempted_minutes;  /* minutes (0 when the exemption is off) */
} FlareDisabilityBuffers;

/* `scene` may be NULL unless params->exempt_direct_sun is set; the exemption
 * path also needs detector_positions / eye_directions (flat 3 * n doubles).
 * Zero re-traces: the reader only walks the stored event store. */
int32_t flare_disability_glare(const void *events, const void *catalog,
                               const void *scene,
                               const double *detector_positions,
                               const double *eye_directions,
                               const FlareDisabilityParams *params,
                               FlareDisabilityBuffers *buffers);

/* 1.7.1: model-aware reader. model 0 = CIE 146:2002, 1 = Holladay/Hassall.
 * max_daily_exceeded_minutes may be NULL; otherwise one value per detector. */
int32_t flare_disability_glare_v2(const void *events, const void *catalog,
                                  const void *scene,
                                  const double *detector_positions,
                                  const double *eye_directions,
                                  const FlareDisabilityParams *params,
                                  FlareDisabilityBuffers *buffers,
                                  uint32_t model,
                                  double *max_daily_exceeded_minutes);

/* 1.7.3: model-aware reader over catalog indices divisible by time_stride;
 * exceeded minutes use catalog_step * time_stride. */
int32_t flare_disability_glare_v2_strided(
    const void *events, const void *catalog, const void *scene,
    const double *detector_positions, const double *eye_directions,
    const FlareDisabilityParams *params, FlareDisabilityBuffers *buffers,
    uint32_t model, double *max_daily_exceeded_minutes, uint32_t time_stride);

/* 1.10.0: additive raw/net/exempt and receiver-projection evidence. */
typedef struct FlareDisabilityExtendedBuffersV1 {
    uint32_t struct_size;
    double *raw_exceeded_minutes;
    double *max_daily_raw_exceeded_minutes;
    double *max_daily_exempted_minutes;
    double *peak_projected_irradiance;
    uint8_t *projection_status; /* 0 = complete, 1 = unavailable */
} FlareDisabilityExtendedBuffersV1;
uint32_t flare_disability_extended_abi(void);
int32_t flare_disability_glare_extended_v1(
    const void *events, const void *catalog, const void *scene,
    const double *detector_positions, const double *eye_directions,
    const FlareDisabilityParams *params, FlareDisabilityBuffers *buffers,
    uint32_t model, double *max_daily_exceeded_minutes, uint32_t time_stride,
    FlareDisabilityExtendedBuffersV1 *extended);

typedef struct FlareHoyBuffers {
    float *values;       /* row-major [hoy][detector] */
    uint32_t *severities;
    float *thetas;
    uint32_t *event_counts;
    uint8_t *computed;   /* one per row */
    uint8_t *sun_up;     /* one per row; geometric sun above the horizon */
} FlareHoyBuffers;

int32_t flare_hoy(const void *events, const void *catalog,
                  const double *hoys, size_t hoy_count,
                  FlareHoyBuffers *out, size_t row_capacity,
                  size_t *out_rows);

/* --- 1.9.2 group-minute export (additive, ABI 4) ------------------------- */
/* Sparse group x calendar-minute rows plus the per-latitude solar calendar
 * mask used to restore "available detectors" in empty daylight minutes.
 *
 * `minute_of_day` follows the catalog's native local-standard clock; a
 * requested time_basis other than 0 (native) or 2 (local standard) is
 * rejected because re-mapping the clock would collide primary keys.
 *
 * The exporter streams rows in ascending (catalog_time_index, group_id)
 * order through the callback in batches of 4,096. A NULL callback performs a
 * count-only pass. `out_rows` receives the emitted row count. */

uint32_t flare_group_minutes_abi(void);
size_t flare_group_minute_row_v1_size(void);
size_t flare_group_minute_options_v1_size(void);

typedef enum FlareReceptorDomainV1 {
    FLARE_DOMAIN_FACADE_WINDOW = 0,
    FLARE_DOMAIN_STATIONARY_PLAZA = 1,
    FLARE_DOMAIN_DRIVER_ROAD = 2
} FlareReceptorDomainV1;

typedef enum FlareReceptorTypeV1 {
    FLARE_RTYPE_WINDOW = 0,
    FLARE_RTYPE_PLAZA = 1,
    FLARE_RTYPE_ROAD_FLAT = 2,
    FLARE_RTYPE_ROAD_SLOPE = 3
} FlareReceptorTypeV1;

typedef struct FlareGroupInfoV1 {
    uint32_t struct_size;              /* sizeof(FlareGroupInfoV1) = 32 */
    uint32_t group_id;                 /* 0..group_count-1, contiguous */
    uint32_t detector_count;           /* must equal the map frequency */
    uint8_t  receptor_domain;          /* FlareReceptorDomainV1 */
    uint8_t  receptor_type;            /* FlareReceptorTypeV1 */
    uint8_t  _pad[2];
    const char *group_code_utf8;       /* e.g. "P1_1A", may be NULL */
    const char *group_name_utf8;       /* e.g. "residential_1A_north", may be NULL */
} FlareGroupInfoV1;

typedef struct FlareGroupMinuteOptionsV1 {
    uint32_t struct_size;              /* sizeof = 32 */
    uint32_t time_basis;               /* 0 native (default), 1 AT, 2 local standard */
    uint32_t domain_mask;              /* bit0 facade, bit1 plaza, bit2 driver */
    uint32_t include_inactive;         /* 0 sparse (default), 1 daylight rows */
    uint32_t start_day_index;          /* 0..364; UINT32_MAX = all */
    uint32_t end_day_index;            /* 0..364; UINT32_MAX = all */
    int32_t  min_altitude_mdeg;        /* <= 0 disables the extra cutoff */
    uint32_t _reserved;
} FlareGroupMinuteOptionsV1;

/* Additive 56-byte tail (set options.struct_size to 56 to use it). Supplying
 * the packed scene + detector positions + gaze vectors applies the same
 * direct-sun exemption as Flare Disability Glare to S4; a 32-byte struct
 * reports the no-exempt count in both S4 columns. */
typedef struct FlareGroupMinuteOptionsV1Ext {
    FlareGroupMinuteOptionsV1 base;
    const void *scene;
    const double *detector_positions;  /* 3 * detector_count */
    const double *eye_directions;      /* 3 * detector_count */
} FlareGroupMinuteOptionsV1Ext;

typedef struct FlareGroupMinuteRowV1 {
    uint32_t struct_size;              /* sizeof = 216 */
    uint32_t group_id;
    uint32_t catalog_time_index;       /* first catalog sample of the minute */
    uint16_t year;
    uint8_t  month;
    uint8_t  day;
    uint8_t  hour;
    uint8_t  minute;
    uint16_t minute_of_day;
    uint16_t day_of_year;
    uint16_t _pad0;

    uint32_t group_detector_count;
    uint32_t available_detectors;      /* detectors with a catalog sample */
    uint32_t active_detectors;         /* detectors with event_count > 0 */
    uint32_t _pad1;

    uint64_t event_count;
    uint32_t two_bounce_event_count;
    uint32_t neg_elev_event_count;
    uint32_t max_n_panels;
    uint32_t _pad2;

    double solar_altitude_deg;
    double max_b_cdm2;
    double mean_lv_cie20_cdm2;
    double max_lv_cie20_cdm2;
    double mean_lv_cie40_cdm2;
    double p50_lv_cie40_cdm2;
    double p95_lv_cie40_cdm2;
    double max_lv_cie40_cdm2;
    double mean_lv_cie60_cdm2;
    double max_lv_cie60_cdm2;
    double mean_lv_holladay_cdm2;
    double max_lv_holladay_cdm2;
    double mean_irefl_wm2;
    double max_irefl_wm2;
    double max_lspec_cdm2;
    double min_theta_view_deg;         /* NaN when the minute has no event */

    uint32_t s1_active_detectors;
    uint32_t s2_active_detectors;
    uint32_t s3_qualified_detectors;
    uint32_t s4_lv_exceeded_detectors;
    uint32_t s4_failed_detectors;
    uint32_t s4_failed_noexempt_detectors;
} FlareGroupMinuteRowV1;

typedef int32_t (*FlareGroupMinuteCallbackV1)(
    const FlareGroupMinuteRowV1 *rows, uint32_t row_count, void *user_data);

/* Return 0 to continue, non-zero to cancel (the call returns status 1). */
int32_t flare_group_minutes_v1(
    const void *events, const void *catalog,
    const uint32_t *detector_group, uint32_t detector_count,
    const FlareGroupInfoV1 *groups, uint32_t group_count,
    const FlareGroupMinuteOptionsV1 *options,
    FlareGroupMinuteCallbackV1 callback, void *user_data,
    uint64_t *out_rows);

/* 1.10.0: per-instant group-minute schema v2; v1's 50 columns are frozen. */
typedef struct FlareGroupMinuteRowV2 {
    uint32_t struct_size;
    uint32_t group_id;
    uint32_t catalog_time_index;
    uint16_t year;
    uint8_t month, day, hour, minute;
    uint16_t minute_of_day, day_of_year, _pad0;
    uint32_t group_detector_count, available_detectors, active_detectors, _pad1;
    uint64_t event_count;
    double solar_altitude_deg, max_b_cdm2;
    double mean_lv_cie20_cdm2, max_lv_cie20_cdm2;
    double mean_lv_cie40_cdm2, max_lv_cie40_cdm2;
    double mean_lv_cie60_cdm2, max_lv_cie60_cdm2;
    double mean_lv_holladay_cdm2, max_lv_holladay_cdm2;
    double mean_irefl_wm2, max_irefl_wm2, peak_projected_irefl_wm2;
    double max_lspec_cdm2, min_theta_view_deg, covered_minutes;
    double raw_s4_exceeded_minutes, net_s4_exceeded_minutes, exempt_s4_minutes;
    uint32_t s1_active_detectors, s2_time_qualified_detectors;
    uint32_t s2_luminance_exceeded_detectors, s3_qualified_detectors;
    uint32_t s4_raw_exceeded_detectors, s4_net_failed_detectors;
    uint8_t coverage_status, rough_coverage, exemption_model, _pad2[3];
} FlareGroupMinuteRowV2;
typedef int32_t (*FlareGroupMinuteCallbackV2)(
    const FlareGroupMinuteRowV2 *rows, uint32_t row_count, void *user_data);
uint32_t flare_group_minutes_v2_abi(void);
size_t flare_group_minute_row_v2_size(void);
int32_t flare_group_minutes_v2(
    const void *events, const void *catalog,
    const uint32_t *detector_group, uint32_t detector_count,
    const FlareGroupInfoV1 *groups, uint32_t group_count,
    const FlareGroupMinuteOptionsV1 *options,
    FlareGroupMinuteCallbackV2 callback, void *user_data,
    uint64_t *out_rows);

/* Solar-calendar mask row, sizeof = 40. */
typedef struct FlareCalendarMaskRowV1 {
    uint32_t struct_size;
    uint32_t time_basis;               /* always 2 (local standard) */
    uint16_t year;
    uint16_t day_of_year;              /* 1..365 (366 in a leap year) */
    uint16_t minute_of_day;            /* 0..1439 */
    uint8_t  month;
    uint8_t  day;
    uint8_t  hour;
    uint8_t  minute;
    uint8_t  is_daylight;              /* solar altitude > 0 deg */
    uint8_t  is_h_ge_10;               /* solar altitude >= 10 deg */
    uint8_t  is_cn24_term_day;         /* 2001 24-term day */
    uint8_t  _pad[3];
    double solar_altitude_deg;
    double solar_azimuth_deg;
} FlareCalendarMaskRowV1;

uint32_t flare_calendar_mask_abi(void);
/* out == NULL reports days * 1,440 rows without filling. */
int32_t flare_calendar_daylight_mask_v1(
    const void *catalog, FlareCalendarMaskRowV1 *out, size_t capacity,
    size_t *out_count);

/* 1.9.4: same mask on an explicit time basis (1 = apparent solar AT,
 * 2 = local standard). The AT mask computes 15*(AT/60 - 12) directly. */
int32_t flare_calendar_daylight_mask_with_basis_v1(
    const void *catalog, uint32_t time_basis,
    FlareCalendarMaskRowV1 *out, size_t capacity, size_t *out_count);

/* 1.11.0: actual selected catalog samples and their clipped coverage. */
typedef struct FlareCatalogCoverageRowV1 {
    uint32_t struct_size;
    uint32_t time_basis;
    uint32_t catalog_time_index;
    uint16_t year;
    uint8_t month, day, hour, minute;
    uint16_t minute_of_day, day_of_year, _pad;
    double covered_minutes;
    double hoy;
} FlareCatalogCoverageRowV1;
uint32_t flare_catalog_coverage_abi(void); /* returns 1 */
size_t flare_catalog_coverage_row_v1_size(void);
int32_t flare_catalog_coverage_v1(
    const void *catalog, uint32_t time_basis, double time_step_minutes,
    FlareCatalogCoverageRowV1 *out, size_t capacity, size_t *out_count);

/* 1.9.6: corrected Shanghai S2. This is a separate ABI-4 additive buffer;
 * the legacy FlareAnnualStandardBuffers layout is unchanged. */
typedef struct FlareAnnualS2BuffersV1 {
    uint32_t struct_size;              /* sizeof = 56 */
    uint32_t group_count;
    uint8_t *time_fail;                /* strictly over 30 min, per group */
    uint8_t *luminance_fail;           /* any event reaches its tier */
    uint8_t *pass;                     /* !(time_fail || luminance_fail) */
    double  *time_max_cont_min;        /* maximum continuous S2 duration */
    float   *peak_b_applicable;        /* peak among 0..45 deg events */
    float   *peak_b_violation;         /* peak among luminance-violating events */
} FlareAnnualS2BuffersV1;

uint32_t flare_annual_s2_abi(void);    /* returns 1 */
int32_t flare_annual_s2_v1(
    const void *events, const void *catalog,
    const uint32_t *detector_group_indices, uint32_t group_count,
    const uint8_t *group_target_types, uint32_t time_stride,
    FlareAnnualS2BuffersV1 *buffers);

/* 1.11.0: additive assessment state, exact S2 evidence and accounting.
 * All per-group arrays have group_count entries. Absent worst-event numeric
 * fields are NaN and absent ids are UINT32_MAX. Legacy buffers stay unchanged. */
typedef struct FlareAnnualAssessmentBuffersV1 {
    uint32_t struct_size;
    uint32_t group_count;
    uint32_t standard;
    uint32_t requested_time_stride;     /* Full: requested stride; Summary: must be 1 */
    uint32_t effective_time_stride;     /* Full: equals requested; Summary: 1 */
    uint32_t _padding;
    FlareAnnualS2BuffersV1 s2;
    uint32_t *rule_version;
    uint8_t *applicability;             /* 1 applicable, 0 not applicable */
    uint8_t *coverage_status;           /* 0 complete, 1 incomplete, 2 N/A, 3 unsupported */
    uint8_t *evaluation_verdict;        /* 0 pass, 1 fail, 2 unknown/not evaluated */
    uint8_t *evidence_status;
    uint64_t *accepted_total;
    uint64_t *retained_rows;
    uint64_t *summarized_total;
    double *peak_b_0_15;
    double *peak_b_15_30;
    double *worst_b;
    double *worst_limit;
    double *worst_excess_ratio;
    double *worst_elevation_deg;
    uint32_t *worst_detector;
    uint32_t *worst_sequence;
    uint32_t *worst_time_index;
    uint32_t *worst_first_face;
    uint8_t *worst_tier;
    int64_t *worst_segment_start_microseconds;
    int64_t *worst_segment_end_microseconds;
} FlareAnnualAssessmentBuffersV1;

uint32_t flare_annual_assessment_abi(void); /* returns 1 */
size_t flare_annual_assessment_v1_size(void);
int32_t flare_rule_version_string(
    uint8_t *out_bytes, size_t out_capacity, size_t *out_written);
int32_t flare_annual_assessment_v1(
    const void *events, const void *catalog,
    const uint32_t *detector_group_indices, uint32_t group_count,
    const uint8_t *group_target_types, uint32_t standard,
    uint32_t include_segments, uint32_t requested_time_stride,
    FlareAnnualBuffers *out, size_t segment_capacity, size_t *out_segments,
    FlareAnnualStandardBuffers *extras,
    FlareAnnualAssessmentBuffersV1 *assessment);

/* 1.12.2 additive: one Annual analysis fills optional Annual rows/extras,
 * assessment state and (when requested) S2 channels/evidence. Passing
 * out = NULL with out_segments != NULL keeps the segment-count query.
 * include_s2_evidence = 0 skips the separate standard-2 evidence sweep for a
 * non-S2 assessment (evidence-dependent output fields are not written); an S2
 * (standard 2) request always derives them from its own analysis. */
int32_t flare_annual_bundle_v1(
    const void *events, const void *catalog,
    const uint32_t *detector_group_indices, uint32_t group_count,
    const uint8_t *group_target_types, uint32_t standard,
    uint32_t include_segments, uint32_t requested_time_stride,
    uint32_t include_s2_evidence,
    FlareAnnualBuffers *out, size_t segment_capacity, size_t *out_segments,
    FlareAnnualStandardBuffers *extras,
    FlareAnnualAssessmentBuffersV1 *assessment);

/* 1.11.0: bounded solve diagnostics. Values are valid only when their mask bit
 * is set. JSON access supports out_bytes=NULL for a length query. */
typedef struct FlareSolveDiagnosticsV1 {
    uint32_t struct_size;
    uint32_t available_mask;
    uint32_t sample_count;
    uint32_t _padding;
    uint64_t generated, traced, sequence_matched, valid_fields, unique;
    uint64_t disk_accepted, stored, summarized, dropped_samples;
} FlareSolveDiagnosticsV1;
uint32_t flare_solve_diagnostics_abi(void); /* returns 1 */
int32_t flare_events_diagnostics_v1(
    const void *events, FlareSolveDiagnosticsV1 *out);
int32_t flare_event_diagnostic_sample_json(
    const void *events, uint32_t index,
    uint8_t *out_bytes, size_t out_capacity, size_t *out_written);

typedef struct FlareAdaptiveSamplingInfoV1 {
    uint32_t struct_size;
    uint32_t enabled;
    uint32_t stable;
    uint32_t incomplete;
    uint32_t round_count;
    uint64_t baseline_rays;
    uint64_t supplemental_rays;
} FlareAdaptiveSamplingInfoV1;
int32_t flare_events_adaptive_sampling_v1(
    const void *events, FlareAdaptiveSamplingInfoV1 *out);

/* 1.12.5 additive: GPU stage timestamps, actual Stage 2 trace/ray counts,
 * attempt totals and Scheme C2 diagnostics. The original FlareCullInfo /
 * flare_events_cull_info symbol and ABI 4 remain unchanged. */
typedef struct FlareCullInfoV2 {
    uint32_t active;
    uint32_t c2_active;
    uint32_t overflow_retries;
    uint32_t _pad;
    uint64_t worklist_items;
    uint64_t worklist_times;
    uint64_t worklist_item_attempts;
    uint64_t worklist_time_attempts;
    uint64_t trace_candidates;
    uint64_t ray_queries;
    uint64_t traced_events;
    uint64_t duplicates;
    uint64_t c2_blocks_tested;
    double chain_seconds;
    double stage1_gpu_seconds;
    double prep_gpu_seconds;
    double stage2_gpu_seconds;
    double readback_seconds;
    double verify_seconds;
    uint8_t reason[128];
} FlareCullInfoV2;
int32_t flare_events_cull_info_v2(
    const void *events, FlareCullInfoV2 *out_info);

#ifdef __cplusplus
}
#endif

#endif
