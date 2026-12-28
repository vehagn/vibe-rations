/* The time step's kernels for a GPU, compiled when a run starts: CUDA C for an NVIDIA GPU
 * (NVRTC), OpenCL C for any other. They are written in what C, CUDA C++ and OpenCL C share,
 * with the few words that differ behind the macros below, so the same source also compiles for
 * a CPU (host.c), where a test runs it a thread at a time against the solver.
 *
 * One thread updates one node, doing what the solver's rows do (src/solver.rs, src/fd.rs,
 * src/cpml.rs) in the same order with the same single-precision operations, so the results
 * are the solver's bit for bit as long as no product is fused into a sum (NVRTC's
 * --fmad=false; a compiler's -ffp-contract=off; OpenCL's FP_CONTRACT OFF, which the OpenCL
 * device writes above this source). Keep it so: when the solver's arithmetic changes, this
 * must follow.
 *
 * Arrays are the solver's padded ones, x fastest. STENCIL_L, the stencil's half-length, and
 * MECHANISMS, how many mechanisms relax the moduli, are defined when compiling for a GPU, so
 * that the loops over them unroll.
 */

#ifdef __cplusplus
extern "C" {
#endif

/* Double precision, which a gradient's sums are kept in. An OpenCL device may be without it
 * (DOUBLES is defined when compiling for one that has it): the correlations then can't run
 * there, and what is double below only keeps its place. Sixty-four-bit integers are `long`
 * in OpenCL C, which has no `long long`. */
#ifdef __OPENCL_VERSION__
#define LONG long
#else
#define LONG long long
#endif
#if defined(__OPENCL_VERSION__) && !defined(DOUBLES)
typedef struct Wide {
    int halves[2];
} Wide;
#else
#ifdef __OPENCL_VERSION__
#pragma OPENCL EXTENSION cl_khr_fp64 : enable
#endif
typedef double Wide;
#endif

/* The numbers every kernel reads, passed by value as its first parameter; its arrays follow as
 * parameters of their own (the families below), since an OpenCL kernel may take no addresses
 * in a structure. Eight-byte members first, then an even number of four-byte ones, so that it
 * has no padding: Args in src/cuda.rs mirrors it from its member `volume` on. */
typedef struct Args {
    Wide volume;        /* a cell's volume */
    int n[3];           /* interior nodes */
    int halo[3];
    int padded[3];
    int lo[3];          /* the layers' widths at the start */
    int hi[3];          /* and the end of each axis */
    int profile_at[3];  /* where each axis's coefficients start in profile */
    int l;              /* the stencil's half-length */
    int free_surface;
    int layers;         /* whether the CPML acts */
    int which;          /* mirror: 0 the velocities, 1 the stresses; inject: 0 into the fields, 1
                         * into e; strain: 0 writes, 1 adds */
    int from;           /* the first term to inject or gather, */
    int to;             /* and the one after the last */
    int row;            /* the step whose values to inject; the sample to gather into */
    int sources;        /* values in a row */
    int check;          /* layout: comes back if the structure arrived whole */
    int skip;           /* inject: leaves out terms whose value is zero, as the adjoint does */
    int mechanisms;     /* relax: the relaxation mechanisms, five at most (MECHANISMS, where
                         * that is defined) */
    int negate;         /* inject: adds the values' negatives, withdrawing them (a step back) */
    int keep;           /* keep, impulse: 1 adds what the relaxations make to kept, 2 writes
                         * it there, a step's alone; 0 keeps nothing */
    int note;           /* keep: writes dz vz on the free surface into noted; strain: reads it
                         * from there */
    float sign;         /* +1 a step, -1 a step taken back; the mirrors' sign */
    float c[3][8];      /* the stencil's coefficients over the spacing along x, y, z */
    /* What steps the mechanisms (attenuation::Stepping); the last two are cubics in 1/Q,
     * three coefficients each: */
    float qb[5];        /* what each mechanism keeps of its memory, */
    float qa[15];       /* what it takes of the strain rate, */
    float qk[3];        /* and what the strain rate itself gains */
} Args;

/* The arrays, in families: after the numbers each kernel takes the families it reads, those
 * ARRAYS_<kernel> names above it, and no others, so that its parameters stay well within the
 * 1024 bytes OpenCL promises (the numbers and eight bytes an array). X(type, name) for each
 * array of a family, in order; Args::arrays in src/cuda.rs passes the same families in the
 * same order, and a test there reads them here. A new array goes in a family, here and in
 * src/cuda.rs's Arrays, and in the lists of the kernels that read it. */
#define A_FIELDS(X)                                                                         \
    X(float, f0) X(float, f1) X(float, f2) X(float, f3) X(float, f4) X(float, f5) X(float, f6) \
    X(float, f7) X(float, f8) /* vx vy vz sxx syy szz sxy sxz syz */
#define A_MATERIAL(X)                                                                       \
    X(float, m0) X(float, m1) X(float, m2) X(float, m3) X(float, m4) X(float, m5) X(float, m6) \
    X(float, m7) /* bx by bz lam l2m mxy mxz myz, each times dt */
/* CPML memory of the velocity update along x, y, z, and of the stress update; then the
 * coefficients: per axis, at nodes then half nodes, a, b, 1/kappa. */
#define A_LAYERS(X)                                                                         \
    X(float, psi_v0) X(float, psi_v1) X(float, psi_v2) X(float, psi_s0) X(float, psi_s1)    \
    X(float, psi_s2) X(float, profile_)
#define A_SPONGE(X) X(float, sponge_)           /* the sponge's factors along x, then y, then z */
/* Point operators' terms: the field, the padded index, the weight, and the source whose value
 * it takes; the sources' values, a row per step; what the receivers' terms read, a row per
 * sample. */
#define A_TERM_FIELD(X) X(int, term_field_)
#define A_TERM_INDEX(X) X(int, term_index_)
#define A_TERM_WEIGHT(X) X(float, term_weight_)
#define A_TERM_SOURCE(X) X(int, term_source_)
#define A_VALUES(X) X(float, values_)
#define A_GATHERED(X) X(float, gathered_)
#define A_PEAK(X) X(float, peak_)               /* the largest velocity of each row of nodes */
/* A gradient's (cuda/replay.rs): the velocities strain differentiates, or copy copies into;
 * the strain rates strain writes or adds to, what inject adds to with which 1; the adjoint
 * strain correlate reads; the forward velocities before the step correlated, and after it; the
 * correlations' sums, eight a padded node (gradient::Sums); the illumination, one an interior
 * node. */
#define A_V(X) X(float, v0) X(float, v1) X(float, v2)
#define A_E(X) X(float, e0) X(float, e1) X(float, e2) X(float, e3) X(float, e4) X(float, e5)
#define A_EA(X)                                                                             \
    X(float, ea0) X(float, ea1) X(float, ea2) X(float, ea3) X(float, ea4) X(float, ea5)
#define A_BEFORE(X) X(float, before0) X(float, before1) X(float, before2)
#define A_AFTER(X) X(float, after0) X(float, after1) X(float, after2)
#define A_SUMS(X) X(Wide, sums_)
#define A_LIT(X) X(Wide, lit_)
/* A medium that attenuates (Relaxation in src/solver.rs): 1/Q of the bulk and of the shear
 * modulus at the nodes, then of the shear modulus where sxy, sxz and syz are; the mechanisms'
 * memory of the dilatation, the xx and yy deviators and the xy, xz and yz shears, each holding
 * every mechanism's interior nodes, one mechanism after another. */
#define A_LOSS(X) X(float, loss0) X(float, loss1) X(float, loss2) X(float, loss3) X(float, loss4)
#define A_PSI_Q(X)                                                                          \
    X(float, psi_q0) X(float, psi_q1) X(float, psi_q2) X(float, psi_q3) X(float, psi_q4)    \
    X(float, psi_q5)
/* A gradient's in such a medium: what the relaxations have made of a run's strain, twelve a
 * padded node (solver.rs's Relaxed): of the dilatation, the xx and yy deviators and the three
 * shears, then each one's derivative with respect to 1/Q; dz vz as the free surface fixed it,
 * a value a node of its plane; the correlations' sums for 1/Q, five a padded node
 * (gradient::Losses). */
#define A_KEPT(X) X(float, kept_)
#define A_NOTED(X) X(float, noted_)
#define A_LOST(X) X(Wide, lost_)
/* A Born run's and a Hessian's there (cuda/hessian.rs): what another run's relaxations made
 * of its last step's strain alone, laid out as kept; the model change's share in the stress
 * update, ten a padded node: the change of lam, of l2m and of the three shear moduli, as the
 * material's sit, then of 1/Q of the bulk modulus at the node, of the shear modulus where
 * sxy, sxz and syz are, and of the shear modulus's own at the node, 1/Qs (zero where Q is
 * held). */
#define A_STEPPED(X) X(float, stepped_)
#define A_MOVED(X) X(float, moved_)

#ifndef STENCIL_L
#define STENCIL_L a.l
#define STENCIL_L_OF(args) ((args)->l)
#else
#define STENCIL_L_OF(args) STENCIL_L
#endif

/* MECHANISMS, the relaxation mechanisms of a medium that attenuates, is defined likewise, so
 * that the loops over them unroll and read the arguments at fixed places. */
#ifndef MECHANISMS
#define MECHANISMS a.mechanisms
#define MECHANISMS_OF(args) ((args)->mechanisms)
#else
#define MECHANISMS_OF(args) MECHANISMS
#endif

/* What the languages word differently. KERNEL(name) opens a kernel, whose numbers are `a` and
 * whose arrays are those ARRAYS_name lists, each a parameter (PARAMETER); GLOBAL marks a
 * pointer into an array; GID(x) is the thread's index along x among all the threads of the
 * launch, whatever their blocks. */
#ifdef __OPENCL_VERSION__
#define GLOBAL __global
#define INLINE
#define KERNEL(name) __kernel void name(Args a ARRAYS_##name(PARAMETER))
#define GID(d) ((int)get_global_id(AXIS_##d))
#define GID64(d) ((LONG)get_global_id(AXIS_##d))
#define AXIS_x 0
#define AXIS_y 1
#define AXIS_z 2
#else
#define GLOBAL
#define INLINE static __forceinline__ __device__
#define KERNEL(name) __global__ void name(Args a ARRAYS_##name(PARAMETER))
#define GID(d) (blockIdx.d * blockDim.d + threadIdx.d)
#define GID64(d) ((LONG)blockIdx.d * blockDim.d + threadIdx.d)
#endif
#define PARAMETER(type, name) , GLOBAL type *name

/* A kernel's arrays: F(q), M(q), PSI_V(q), PSI_S(q), V(q), E(q), EA(q), BEFORE(q), AFTER(q),
 * LOSS(q), PSI_Q(q) and ARRAY(name), q written as a digit; FIELD(q) is field q for a q worked
 * out as it runs, in a kernel that says FIELDS first, and INTO(q) after TARGETS what `which`
 * says a source adds to, field q or e's q. */
#define F(q) f##q
#define M(q) m##q
#define PSI_V(q) psi_v##q
#define PSI_S(q) psi_s##q
#define V(q) v##q
#define E(q) e##q
#define EA(q) ea##q
#define BEFORE(q) before##q
#define AFTER(q) after##q
#define LOSS(q) loss##q
#define PSI_Q(q) psi_q##q
#define ARRAY(name) name##_
#define FIELDS GLOBAL float *fields[9] = {f0, f1, f2, f3, f4, f5, f6, f7, f8};
#define FIELD(q) fields[q]
#define TARGETS                                                                       \
    GLOBAL float *targets[9] = {a.which ? e0 : f0, a.which ? e1 : f1, a.which ? e2 : f2, \
                                a.which ? e3 : f3, a.which ? e4 : f4, a.which ? e5 : f5, \
                                f6,                f7,                f8};
#define INTO(q) targets[q]

/* The derivative half a node forward of r along stride s (Stencil::forward). */
INLINE float forward(GLOBAL const float *f, int r, int s, const float *c, int l)
{
    float d = c[0] * (f[r + s] - f[r]);
    for (int k = 1; k < l; k++)
        d += c[k] * (f[r + (k + 1) * s] - f[r - k * s]);
    return d;
}

/* The derivative half a node backward of r (Stencil::backward). */
INLINE float backward(GLOBAL const float *f, int r, int s, const float *c, int l)
{
    float d = c[0] * (f[r] - f[r - s]);
    for (int k = 1; k < l; k++)
        d += c[k] * (f[r + k * s] - f[r - (k + 1) * s]);
    return d;
}

/* The slab index of node p of n along an axis with layers lo and hi wide, or -1 outside
 * them (CpmlAxis::slab). */
INLINE int slab(int p, int n, int lo, int hi)
{
    if (p < lo)
        return p;
    if (p >= n - hi)
        return lo + p - (n - hi);
    return -1;
}

/* A derivative d damped by a layer (cpml::update): p holds a, b and 1/kappa for w slab
 * nodes each, psi its memory. */
INLINE float damped(float d, GLOBAL float *psi, GLOBAL const float *p, int w, int s)
{
    float memory = p[w + s] * *psi + p[s] * d;
    *psi = memory;
    return d * p[2 * w + s] + memory;
}

/* The node (i, j, k) a thread of a sweep over the interior updates, and its padded index r;
 * a thread past the last node has none. */
#define NODE \
    int i = GID(x); \
    int j = GID(y); \
    int k = GID(z); \
    if (i >= a.n[0] || j >= a.n[1] || k >= a.n[2]) \
        return; \
    int r = ((k + a.halo[2]) * a.padded[1] + j + a.halo[1]) * a.padded[0] + i + a.halo[0];

/* The distance in memory between neighbours along y and z. */
#define STRIDES \
    const int sy = a.padded[0]; \
    const int sz = a.padded[0] * a.padded[1];

/* Adds sign times the velocity increment (VelocityUpdate::row). */
#define ARRAYS_velocity(X) A_FIELDS(X) A_MATERIAL(X) A_LAYERS(X)
KERNEL(velocity)
{
    NODE
    STRIDES
    GLOBAL const float *sxx = F(3), *syy = F(4), *szz = F(5);
    GLOBAL const float *sxy = F(6), *sxz = F(7), *syz = F(8);
    const int l = STENCIL_L;
    float d0 = forward(sxx, r, 1, a.c[0], l);   /* dx sxx at i+1/2 */
    float d2 = backward(sxz, r, sz, a.c[2], l); /* dz sxz at k */
    float d3 = backward(sxy, r, 1, a.c[0], l);  /* dx sxy at i */
    float d5 = backward(syz, r, sz, a.c[2], l); /* dz syz at k */
    float d6 = backward(sxz, r, 1, a.c[0], l);  /* dx sxz at i */
    float d8 = forward(szz, r, sz, a.c[2], l);  /* dz szz at k+1/2 */
    float d1 = 0.0f, d4 = 0.0f, d7 = 0.0f;
    if (a.n[1] > 1) {
        d1 = backward(sxy, r, sy, a.c[1], l); /* dy sxy at j */
        d4 = forward(syy, r, sy, a.c[1], l);  /* dy syy at j+1/2 */
        d7 = backward(syz, r, sy, a.c[1], l); /* dy syz at j */
    }
    /* The layers' memory along x holds, per plane and row, each term's slab; along y, per
     * plane and slab row, each term's row; along z, per slab plane and row, the same
     * (Outputs::row). At half nodes: dx sxx, dy syy and dz szz; the rest at nodes. */
    if (a.layers) {
        int w, s;
        GLOBAL const float *p;
        w = a.lo[0] + a.hi[0];
        s = slab(i, a.n[0], a.lo[0], a.hi[0]);
        if (s >= 0) {
            GLOBAL float *q = PSI_V(0) + (k * a.n[1] + j) * 3 * w + s;
            p = ARRAY(profile) + a.profile_at[0];
            d0 = damped(d0, q, p + 3 * w, w, s);
            d3 = damped(d3, q + w, p, w, s);
            d6 = damped(d6, q + 2 * w, p, w, s);
        }
        w = a.lo[1] + a.hi[1];
        s = slab(j, a.n[1], a.lo[1], a.hi[1]);
        if (s >= 0) {
            GLOBAL float *q = PSI_V(1) + (k * w + s) * 3 * a.n[0] + i;
            p = ARRAY(profile) + a.profile_at[1];
            d1 = damped(d1, q, p, w, s);
            d4 = damped(d4, q + a.n[0], p + 3 * w, w, s);
            d7 = damped(d7, q + 2 * a.n[0], p, w, s);
        }
        w = a.lo[2] + a.hi[2];
        s = slab(k, a.n[2], a.lo[2], a.hi[2]);
        if (s >= 0) {
            GLOBAL float *q = PSI_V(2) + (s * a.n[1] + j) * 3 * a.n[0] + i;
            p = ARRAY(profile) + a.profile_at[2];
            d2 = damped(d2, q, p, w, s);
            d5 = damped(d5, q + a.n[0], p, w, s);
            d8 = damped(d8, q + 2 * a.n[0], p + 3 * w, w, s);
        }
    }
    F(0)[r] += a.sign * (M(0)[r] * (d0 + d1 + d2));
    F(1)[r] += a.sign * (M(1)[r] * (d3 + d4 + d5));
    F(2)[r] += a.sign * (M(2)[r] * (d6 + d7 + d8));
}

/* The nine derivatives of velocity a stress update takes at the thread's node, d0 to d8, the
 * layers' correction made, and `surface`, whether the node is on a free surface
 * (StressUpdate::row). */
#define DERIVATIVES_OF_VELOCITY \
    GLOBAL const float *vx = F(0), *vy = F(1), *vz = F(2); \
    const int l = STENCIL_L; \
    const int surface = a.free_surface && k == 0; \
    float d0 = backward(vx, r, 1, a.c[0], l); /* dx vx at i */ \
    /* On the free surface the condition szz = 0 replaces dz vz. */ \
    float d2 = surface ? 0.0f : backward(vz, r, sz, a.c[2], l); /* dz vz at k */ \
    float d4 = forward(vy, r, 1, a.c[0], l);  /* dx vy at i+1/2 */ \
    float d5 = forward(vx, r, sz, a.c[2], l); /* dz vx at k+1/2 */ \
    float d7 = forward(vy, r, sz, a.c[2], l); /* dz vy at k+1/2 */ \
    float d6 = forward(vz, r, 1, a.c[0], l);  /* dx vz at i+1/2 */ \
    float d1 = 0.0f, d3 = 0.0f, d8 = 0.0f; \
    if (a.n[1] > 1) { \
        d1 = backward(vy, r, sy, a.c[1], l); /* dy vy at j */ \
        d3 = forward(vx, r, sy, a.c[1], l);  /* dy vx at j+1/2 */ \
        d8 = forward(vz, r, sy, a.c[1], l);  /* dy vz at j+1/2 */ \
    } \
    /* At nodes: dx vx, dy vy and dz vz (the first along each axis); the rest at half nodes. */ \
    if (a.layers) { \
        int w, s; \
        GLOBAL const float *p; \
        w = a.lo[0] + a.hi[0]; \
        s = slab(i, a.n[0], a.lo[0], a.hi[0]); \
        if (s >= 0) { \
            GLOBAL float *q = PSI_S(0) + (k * a.n[1] + j) * 3 * w + s; \
            p = ARRAY(profile) + a.profile_at[0]; \
            d0 = damped(d0, q, p, w, s); \
            d4 = damped(d4, q + w, p + 3 * w, w, s); \
            d6 = damped(d6, q + 2 * w, p + 3 * w, w, s); \
        } \
        w = a.lo[1] + a.hi[1]; \
        s = slab(j, a.n[1], a.lo[1], a.hi[1]); \
        if (s >= 0) { \
            GLOBAL float *q = PSI_S(1) + (k * w + s) * 3 * a.n[0] + i; \
            p = ARRAY(profile) + a.profile_at[1]; \
            d1 = damped(d1, q, p, w, s); \
            d3 = damped(d3, q + a.n[0], p + 3 * w, w, s); \
            d8 = damped(d8, q + 2 * a.n[0], p + 3 * w, w, s); \
        } \
        w = a.lo[2] + a.hi[2]; \
        s = slab(k, a.n[2], a.lo[2], a.hi[2]); \
        if (s >= 0) { \
            GLOBAL float *q = PSI_S(2) + (s * a.n[1] + j) * 3 * a.n[0] + i; \
            p = ARRAY(profile) + a.profile_at[2]; \
            d2 = damped(d2, q, p, w, s); \
            d5 = damped(d5, q + a.n[0], p + 3 * w, w, s); \
            d7 = damped(d7, q + 2 * a.n[0], p + 3 * w, w, s); \
        } \
    }

/* Adds sign times the stress increment (StressUpdate::row). */
#define ARRAYS_stress(X) A_FIELDS(X) A_MATERIAL(X) A_LAYERS(X)
KERNEL(stress)
{
    NODE
    STRIDES
    DERIVATIVES_OF_VELOCITY
    const float lam = M(3)[r], l2m = M(4)[r];
    if (surface) {
        /* With szz = 0, dz vz = -lam/(lam + 2 mu) (dx vx + dy vy). */
        const float q = l2m > 0.0f ? lam * lam / l2m : 0.0f;
        const float u = l2m - q, v = lam - q;
        F(3)[r] += a.sign * (u * d0 + v * d1);
        F(4)[r] += a.sign * (v * d0 + u * d1);
        F(5)[r] = 0.0f;
    } else {
        F(3)[r] += a.sign * (l2m * d0 + lam * (d1 + d2));
        F(4)[r] += a.sign * (l2m * d1 + lam * (d0 + d2));
        F(5)[r] += a.sign * (l2m * d2 + lam * (d0 + d1));
    }
    F(6)[r] += a.sign * (M(5)[r] * (d3 + d4));
    F(7)[r] += a.sign * (M(6)[r] * (d5 + d6));
    F(8)[r] += a.sign * (M(7)[r] * (d7 + d8));
}

/* A third, as the solver's THIRD rounds it: written out, so that no compiler divides. */
#define THIRD 0.33333334f

/* c0 s + c1 s^2 + c2 s^3: a step's coefficient where a modulus has 1/Q = s (solver.rs's
 * cubic). */
INLINE float cubic(const float *c, float s)
{
    return ((c[2] * s + c[1]) * s + c[0]) * s;
}

/* A strain rate e through the relaxation of a modulus whose 1/Q is s (solver.rs's relax):
 * each mechanism's memory, psi's every len values, becomes b psi + a(s) e, and what the
 * modulus then multiplies is e + k(s) e and their sum. */
INLINE float relaxed(float e, float s, GLOBAL float *psi, int len, const Args *a)
{
    float out = cubic(a->qk, s) * e + e;
    for (int m = 0; m < MECHANISMS_OF(a); m++) {
        const float memory = a->qb[m] * psi[m * len] + cubic(a->qa + 3 * m, s) * e;
        psi[m * len] = memory;
        out += memory;
    }
    return out;
}

/* c0 + 2 c1 s + 3 c2 s^2: cubic's derivative with respect to s (solver.rs's slope). */
INLINE float slope(const float *c, float s)
{
    return ((3.0f * c[2]) * s + 2.0f * c[1]) * s + c[0];
}

/* relaxed, keeping for a gradient what it makes (solver.rs's relax with `keep`): kept[0], the
 * strain's sum, gains what the modulus multiplies, and kept[6] that's derivative with respect
 * to s, k'(s) e and each mechanism's memory times a'(s)/a(s), a memory being a(s) times what a
 * unit coefficient would have left; where a(s) is zero its share is left out. With keep 2
 * both are this step's alone, as if they had been zero. */
INLINE float relaxed_keeping(float e, float s, GLOBAL float *psi, int len, const Args *a,
                             GLOBAL float *kept)
{
    const int alone = a->keep == 2;
    float out = cubic(a->qk, s) * e + e;
    float lost = slope(a->qk, s) * e + (alone ? 0.0f : kept[6]);
    for (int m = 0; m < MECHANISMS_OF(a); m++) {
        const float weight = cubic(a->qa + 3 * m, s);
        const float memory = a->qb[m] * psi[m * len] + weight * e;
        psi[m * len] = memory;
        out += memory;
        const float gain = weight != 0.0f ? slope(a->qa + 3 * m, s) / weight : 0.0f;
        lost = gain * memory + lost;
    }
    kept[6] = lost;
    kept[0] = (alone ? 0.0f : kept[0]) + out;
    return out;
}

/* The stress increment of a medium that attenuates at the thread's node
 * (Relaxation::update): the moduli are the unrelaxed ones, the shear stresses take their
 * strain rates through the shear modulus's relaxation, and the normal ones the dilatation
 * through the bulk modulus's and the deviators through the shear modulus's. Forward only,
 * with the layers. R(e, s, psi, c) is strain rate c of kept's six through its relaxation, and
 * NOTED(d) takes dz vz as the free surface fixes it. */
#define RELAXATION(R, NOTED) \
    NODE \
    STRIDES \
    DERIVATIVES_OF_VELOCITY \
    /* The node's memory of the first mechanism in each array, and how far on the next \
     * mechanism's is. */ \
    const int len = a.n[0] * a.n[1] * a.n[2]; \
    const int at = (k * a.n[1] + j) * a.n[0] + i; \
    F(6)[r] = M(5)[r] * R(d3 + d4, LOSS(2)[r], PSI_Q(3) + at, 3) + F(6)[r]; \
    F(7)[r] = M(6)[r] * R(d5 + d6, LOSS(3)[r], PSI_Q(4) + at, 4) + F(7)[r]; \
    F(8)[r] = M(7)[r] * R(d7 + d8, LOSS(4)[r], PSI_Q(5) + at, 5) + F(8)[r]; \
    \
    const float bulk = LOSS(0)[r], shear = LOSS(1)[r]; \
    const float two_mu = M(4)[r] - M(3)[r]; \
    const float kappa = two_mu * THIRD + M(3)[r]; \
    if (surface) { \
        /* szz stays zero: with the memory as it stands, the one dz vz that leaves it so. What \
         * each relaxation makes of a unit strain rate this step, and what its memory adds \
         * whatever the strain rate. */ \
        float of_bulk = 1.0f + cubic(a.qk, bulk); \
        float of_shear = 1.0f + cubic(a.qk, shear); \
        float kept = 0.0f, kept_zz = 0.0f; \
        GLOBAL const float *qt = PSI_Q(0) + at, *qx = PSI_Q(1) + at, *qy = PSI_Q(2) + at; \
        for (int m = 0; m < MECHANISMS; m++) { \
            of_bulk += cubic(a.qa + 3 * m, bulk); \
            of_shear += cubic(a.qa + 3 * m, shear); \
            kept += a.qb[m] * qt[m * len]; \
            kept_zz -= a.qb[m] * (qx[m * len] + qy[m * len]); \
        } \
        const float stiff = kappa * of_bulk, rigid = two_mu * of_shear; \
        const float across = d0 + d1; \
        const float pull = (stiff - rigid * THIRD) * across + kappa * kept + two_mu * kept_zz; \
        const float hold = stiff + 2.0f * THIRD * rigid; \
        d2 = hold > 0.0f ? -pull / hold : 0.0f; \
        NOTED(d2) \
    } \
    const float theta = (d0 + d1) + d2; \
    const float third = theta * THIRD; \
    d0 -= third; \
    d1 -= third; \
    const float of_theta = R(theta, bulk, PSI_Q(0) + at, 0); \
    const float of_xx = R(d0, shear, PSI_Q(1) + at, 1); \
    const float of_yy = R(d1, shear, PSI_Q(2) + at, 2); \
    const float pressure = kappa * of_theta; \
    F(3)[r] += two_mu * of_xx + pressure; \
    F(4)[r] += two_mu * of_yy + pressure; \
    if (surface) \
        F(5)[r] = 0.0f; \
    else \
        F(5)[r] += pressure - two_mu * (of_xx + of_yy);

/* Adds the stress increment of a medium that attenuates (Relaxation::update). */
#define RELAXED_ALONE(e, s, psi, c) relaxed(e, s, psi, len, &a)
#define NOTED_NOWHERE(d)
#define ARRAYS_relax(X) A_FIELDS(X) A_MATERIAL(X) A_LAYERS(X) A_LOSS(X) A_PSI_Q(X)
KERNEL(relax)
{
    RELAXATION(RELAXED_ALONE, NOTED_NOWHERE)
}

/* The same increment for the two runs of a gradient (Solver::step_stress_keeping): with keep,
 * an adjoint run's, keeping what the relaxations make of its strain rates; with note, a
 * forward run's, noting dz vz as its free surface fixed it. The stresses and the memory are
 * relax's bit for bit. */
#define RELAXED_KEPT(e, s, psi, c) \
    (a.keep ? relaxed_keeping(e, s, psi, len, &a, ARRAY(kept) + (LONG)12 * r + c) \
            : relaxed(e, s, psi, len, &a))
#define NOTED_THERE(d) \
    if (a.note) \
        ARRAY(noted)[j * a.n[0] + i] = d;
#define ARRAYS_keep(X)  \
    A_FIELDS(X) A_MATERIAL(X) A_LAYERS(X) A_LOSS(X) A_PSI_Q(X) A_KEPT(X) A_NOTED(X)
KERNEL(keep)
{
    RELAXATION(RELAXED_KEPT, NOTED_THERE)
}

/* What the relaxations at a node make of a strain at once (solver.rs's AtOnce): the unrelaxed
 * bulk modulus and twice the shear modulus, times dt; what each one's relaxation makes of a
 * unit strain, 1 + k(s) + the sum of a(s); and that's derivative with respect to 1/Q. */
typedef struct AtOnce {
    float kappa, two_mu;
    float of_bulk, of_shear;
    float lost_bulk, lost_shear;
} AtOnce;

/* Those of a node whose moduli (times dt) are lam and l2m and whose 1/Q are sb, of the bulk
 * modulus, and ss, of the shear modulus (Solver::at_once). */
INLINE void at_once(float lam, float l2m, float sb, float ss, const Args *a, AtOnce *o)
{
    const float two_mu = l2m - lam;
    float of_bulk = 1.0f + cubic(a->qk, sb), of_shear = 1.0f + cubic(a->qk, ss);
    float lost_bulk = slope(a->qk, sb), lost_shear = slope(a->qk, ss);
    for (int m = 0; m < MECHANISMS_OF(a); m++) {
        const float in_bulk = cubic(a->qa + 3 * m, sb), in_shear = cubic(a->qa + 3 * m, ss);
        of_bulk += in_bulk;
        of_shear += in_shear;
        if (in_bulk != 0.0f)
            lost_bulk += slope(a->qa + 3 * m, sb);
        if (in_shear != 0.0f)
            lost_shear += slope(a->qa + 3 * m, ss);
    }
    o->two_mu = two_mu;
    o->kappa = two_mu * THIRD + lam;
    o->of_bulk = of_bulk;
    o->of_shear = of_shear;
    o->lost_bulk = lost_bulk;
    o->lost_shear = lost_shear;
}

/* The ezz a free surface takes so that szz stays as it is, for strains across it whose sum is
 * `across` and a change `pull` that szz would have gained besides (AtOnce::held). */
INLINE float held(const AtOnce *o, float pull, float across)
{
    const float stiff = o->kappa * o->of_bulk, rigid = o->two_mu * o->of_shear;
    const float whole = (stiff - rigid * THIRD) * across + pull;
    const float hold = stiff + 2.0f * THIRD * rigid;
    return hold > 0.0f ? -whole / hold : 0.0f;
}

/* Takes the strains x0, x1 and x2 (exx, eyy, ezz) at a node through its relaxations at once
 * (Solver::take_strain): sxx, syy, szz, the first mechanism's memory qt, qx, qy and kept are
 * the node's own; on the free surface szz is left as it is. With keep, kept gains what the
 * stress update would have kept of them. */
INLINE void take_strain(GLOBAL float *sxx, GLOBAL float *syy, GLOBAL float *szz,
                        GLOBAL float *qt, GLOBAL float *qx, GLOBAL float *qy, GLOBAL float *kept,
                        int len, float sb, float ss, float x0, float x1, float x2, int surface,
                        const AtOnce *o, const Args *a)
{
    const float theta = (x0 + x1) + x2;
    const float third = theta * THIRD;
    const float dx = x0 - third, dy = x1 - third;
    for (int m = 0; m < MECHANISMS_OF(a); m++) {
        const float in_bulk = cubic(a->qa + 3 * m, sb), in_shear = cubic(a->qa + 3 * m, ss);
        qt[m * len] += in_bulk * theta;
        qx[m * len] += in_shear * dx;
        qy[m * len] += in_shear * dy;
    }
    const float rt = o->of_bulk * theta, rx = o->of_shear * dx, ry = o->of_shear * dy;
    const float pressure = o->kappa * rt;
    *sxx += o->two_mu * rx + pressure;
    *syy += o->two_mu * ry + pressure;
    if (!surface)
        *szz += pressure - o->two_mu * (rx + ry);
    if (a->keep) {
        kept[0] += rt;
        kept[1] += rx;
        kept[2] += ry;
        kept[6] += o->lost_bulk * theta;
        kept[7] += o->lost_shear * dx;
        kept[8] += o->lost_shear * dy;
    }
}

/* Adds strains to a run in a medium that attenuates, as if its last stress update's strain
 * rates had held them (Solver::add_strain): terms from..to, one after another in one thread,
 * each a node (term_index) with a weight for exx, eyy and ezz (three a term in term_weight)
 * times the value of its source in row `row`; a term whose value is zero adds nothing. A
 * pressure residual enters an adjoint run so (Adjoint's Samples::strain). On the free
 * surface ezz is not the term's but the one that leaves szz as it is. */
#define ARRAYS_impulse(X)                                                                    \
    A_FIELDS(X) A_MATERIAL(X) A_TERM_INDEX(X) A_TERM_WEIGHT(X) A_TERM_SOURCE(X) A_VALUES(X)  \
    A_LOSS(X) A_PSI_Q(X) A_KEPT(X)
KERNEL(impulse)
{
    if (GID(x) != 0)
        return;
    const int len = a.n[0] * a.n[1] * a.n[2];
    const int plane = a.padded[0] * a.padded[1];
    GLOBAL const float *value = ARRAY(values) + a.row * a.sources;
    for (int t = a.from; t < a.to; t++) {
        const float v = value[ARRAY(term_source)[t]];
        if (v == 0.0f)
            continue;
        const int p = ARRAY(term_index)[t];
        const int k = p / plane - a.halo[2];
        const int j = p / a.padded[0] % a.padded[1] - a.halo[1];
        const int i = p % a.padded[0] - a.halo[0];
        const int at = (k * a.n[1] + j) * a.n[0] + i;
        const int surface = a.free_surface && k == 0;
        const float sb = LOSS(0)[p], ss = LOSS(1)[p];
        AtOnce o;
        at_once(M(3)[p], M(4)[p], sb, ss, &a, &o);
        GLOBAL const float *w = ARRAY(term_weight) + 3 * t;
        const float x0 = w[0] * v, x1 = w[1] * v, x2 = w[2] * v;
        const float zz = surface ? held(&o, 0.0f, x0 + x1) : x2;
        take_strain(F(3) + p, F(4) + p, F(5) + p, PSI_Q(0) + at, PSI_Q(1) + at, PSI_Q(2) + at,
                    ARRAY(kept) + (a.keep ? (LONG)12 * p : 0), len, sb, ss, x0, x1, zz, surface,
                    &o, &a);
    }
}

/* Damps every field inside the side layers by the sponge's factors (Solver::damp_layers). */
#define ARRAYS_damp(X) A_FIELDS(X) A_SPONGE(X)
KERNEL(damp)
{
    NODE
    FIELDS
    GLOBAL const float *fx = ARRAY(sponge), *fy = fx + a.n[0], *fz = fy + a.n[1];
    const float yz = fy[j] * fz[k];
    float factor;
    if (yz < 1.0f)
        factor = yz * fx[i];
    else if (i < a.lo[0] || i >= a.n[0] - a.hi[0])
        factor = fx[i];
    else
        return;
    for (int q = 0; q < 9; q++)
        FIELD(q)[r] *= factor;
}

/* Mirrors the velocities (which = 0), or szz, sxz and syz (1), across the free surface with
 * sign (Solver::mirror_velocity, Solver::mirror_stress): a thread for each value of a padded
 * plane and each plane above the surface. */
#define ARRAYS_mirror(X) A_FIELDS(X)
KERNEL(mirror)
{
    const int p = GID(x);
    const int m = GID(y) + 1;
    const int len = a.padded[0] * a.padded[1];
    const int s = a.halo[2]; /* the surface's plane */
    if (p >= len || m > s)
        return;
    /* A plane above takes the plane as far below; what sits half a node down, the one before
     * that. */
    const int above = (s - m) * len + p, on = (s + m) * len + p, before = on - len;
    if (a.which == 0) {
        F(0)[above] = a.sign * F(0)[on];
        F(1)[above] = a.sign * F(1)[on];
        F(2)[above] = a.sign * F(2)[before];
    } else {
        F(5)[above] = a.sign * F(5)[on];
        F(7)[above] = a.sign * F(7)[before];
        F(8)[above] = a.sign * F(8)[before];
    }
}

/* Adds the sources' terms from..to for step `row`, each target's one after another as the
 * solver adds them (PointOp::inject): a thread for each target, the field and index terms
 * add to, which the terms come grouped by (Terms::by_target), so the thread of a target's
 * first term adds all of them and the others do nothing. Terms may share a target (the
 * receivers' interpolation overlaps) but not across threads, so no two threads add to one
 * value. Into the fields, or with which 1 into e (the adjoint strain, as
 * gradient::PressureResiduals::add does); with skip, a term whose value is zero adds nothing,
 * as in Adjoint's injections; with negate, each value's negative, as Source::withdraw takes
 * a step's sources back. */
#define ARRAYS_inject(X)                                                                       \
    A_FIELDS(X) A_TERM_FIELD(X) A_TERM_INDEX(X) A_TERM_WEIGHT(X) A_TERM_SOURCE(X) A_VALUES(X)  \
    A_E(X)
KERNEL(inject)
{
    const int first = a.from + GID(x);
    if (first >= a.to)
        return;
    GLOBAL const int *field = ARRAY(term_field);
    GLOBAL const int *index = ARRAY(term_index);
    const int f = field[first], i = index[first];
    if (first > a.from && field[first - 1] == f && index[first - 1] == i)
        return;
    TARGETS
    GLOBAL const float *value = ARRAY(values) + a.row * a.sources;
    for (int t = first; t < a.to && field[t] == f && index[t] == i; t++) {
        const float v = value[ARRAY(term_source)[t]];
        const float x = a.negate ? -v : v;
        if (a.skip && x == 0.0f)
            continue;
        INTO(f)[i] += ARRAY(term_weight)[t] * x;
    }
}

/* Copies what the receivers' terms from..to read into row `row` of gathered; the weighted
 * sums are taken where the traces are kept. */
#define ARRAYS_gather(X) A_FIELDS(X) A_TERM_FIELD(X) A_TERM_INDEX(X) A_GATHERED(X)
KERNEL(gather)
{
    const int t = a.from + GID(x);
    if (t >= a.to)
        return;
    FIELDS
    ARRAY(gathered)[a.row * (a.to - a.from) + t - a.from] =
        FIELD(ARRAY(term_field)[t])[ARRAY(term_index)[t]];
}

/* Puts back what gather read into its first row from term 0 on: for each term t of
 * from..to, value t of gathered, into the field and index the term reads. A band's record
 * (solver::Band::restore_velocity and restore_stress, a step taken back), its velocities'
 * terms and its stresses' each put back by a launch of their own. */
#define ARRAYS_place(X) A_FIELDS(X) A_TERM_FIELD(X) A_TERM_INDEX(X) A_GATHERED(X)
KERNEL(place)
{
    const int t = a.from + GID(x);
    if (t >= a.to)
        return;
    FIELDS
    FIELD(ARRAY(term_field)[t])[ARRAY(term_index)[t]] = ARRAY(gathered)[t];
}

/* The largest particle-velocity component of each row of nodes, or infinity if any is not
 * finite (Solver::peak_velocity): a thread per row. */
#define ARRAYS_peak(X) A_FIELDS(X) A_PEAK(X)
KERNEL(peak)
{
    const int j = GID(x);
    const int k = GID(y);
    if (j >= a.n[1] || k >= a.n[2])
        return;
    const int r = ((k + a.halo[2]) * a.padded[1] + j + a.halo[1]) * a.padded[0] + a.halo[0];
    const float largest = 3.4028235e38f;
    float best = 0.0f;
    FIELDS
    for (int q = 0; q < 3; q++) {
        for (int i = 0; i < a.n[0]; i++) {
            float x = FIELD(q)[r + i];
            x = x < 0.0f ? -x : x;
            if (!(x <= largest))
                x = largest * 2.0f;
            if (x > best)
                best = x;
        }
    }
    ARRAY(peak)[k * a.n[1] + j] = best;
}

/* The strain rates of the velocities vx, vy, vz at node r on interior plane k
 * (Solver::strain_rate_at): dx vx, dy vy, dz vz, dy vx + dx vy, dz vx + dx vz and
 * dz vy + dy vz, each where the stress it changes sits and each sum of two derivatives
 * rounded, into e. Without the layers; on the free surface dz vz is zero. */
INLINE void strain_rates(GLOBAL const float *vx, GLOBAL const float *vy, GLOBAL const float *vz,
                         int r, int k, const Args *a, float *e)
{
    const int sy = a->padded[0];
    const int sz = a->padded[0] * a->padded[1];
    const int l = STENCIL_L_OF(a);
    float d0 = backward(vx, r, 1, a->c[0], l);
    float d2 = a->free_surface && k == 0 ? 0.0f : backward(vz, r, sz, a->c[2], l);
    float d4 = forward(vy, r, 1, a->c[0], l);
    float d5 = forward(vx, r, sz, a->c[2], l);
    float d6 = forward(vz, r, 1, a->c[0], l);
    float d7 = forward(vy, r, sz, a->c[2], l);
    float d1 = 0.0f, d3 = 0.0f, d8 = 0.0f;
    if (a->n[1] > 1) {
        d1 = backward(vy, r, sy, a->c[1], l);
        d3 = forward(vx, r, sy, a->c[1], l);
        d8 = forward(vz, r, sy, a->c[1], l);
    }
    e[0] = d0;
    e[1] = d1;
    e[2] = d2;
    e[3] = d3 + d4;
    e[4] = d5 + d6;
    e[5] = d7 + d8;
}

/* The strain rates of the velocities v (Solver::strain_rate), written into e, or with
 * which 1 added to it (Solver::add_strain_rate). With note, dz vz on the free surface is the
 * one noted there, which a step in a medium that attenuates fixed through its memory. */
#define ARRAYS_strain(X) A_V(X) A_E(X) A_NOTED(X)
KERNEL(strain)
{
    NODE
    float d[6];
    strain_rates(V(0), V(1), V(2), r, k, &a, d);
    if (a.note && a.free_surface && k == 0)
        d[2] = ARRAY(noted)[j * a.n[0] + i];
    if (a.which) {
        E(0)[r] += d[0];
        E(1)[r] += d[1];
        E(2)[r] += d[2];
        E(3)[r] += d[3];
        E(4)[r] += d[4];
        E(5)[r] += d[5];
    } else {
        E(0)[r] = d[0];
        E(1)[r] = d[1];
        E(2)[r] = d[2];
        E(3)[r] = d[3];
        E(4)[r] = d[4];
        E(5)[r] = d[5];
    }
}

#if !defined(__OPENCL_VERSION__) || defined(DOUBLES)
/* Adds a forward step's correlations with the adjoint step that pairs with it at one
 * position (gradient::correlate_at), in double precision and in its order: -W ea (x) e for
 * the stiffness, the adjoint velocities v times the forward velocities' change for the
 * density. On the free surface (surface) a cell's share is half for what sits on it
 * (Solver::cell_share). */
INLINE void correlate_terms(GLOBAL Wide *sum, double volume, int surface, const float *ea,
                            const float *e, const float *v, const float *change)
{
    const double w_normal = volume * (surface ? 0.5 : 1.0);
    const double w_xy = w_normal, w_xz = volume, w_yz = volume;
    const double xx = -w_normal * (double)ea[0];
    const double yy = -w_normal * (double)ea[1];
    const double zz = -w_normal * (double)ea[2];
    const double exx = e[0], eyy = e[1], ezz = e[2];
    if (surface) {
        sum[3] += xx * exx + yy * eyy;
        sum[4] += xx * eyy + yy * exx;
    } else {
        sum[3] += xx * exx + yy * eyy + zz * ezz;
        sum[4] += xx * (eyy + ezz) + yy * (exx + ezz) + zz * (exx + eyy);
    }
    sum[5] += -w_xy * (double)ea[3] * (double)e[3];
    sum[6] += -w_xz * (double)ea[4] * (double)e[4];
    sum[7] += -w_yz * (double)ea[5] * (double)e[5];
    sum[0] += (double)v[0] * (double)change[0];
    sum[1] += (double)v[1] * (double)change[1];
    sum[2] += (double)v[2] * (double)change[2];
}

/* Adds a forward step's correlations with the adjoint step that pairs with it
 * (gradient::correlate) at every node: the adjoint strain ea, the forward strain rates e,
 * the adjoint velocities (the fields' first three) and the forward velocities' change from
 * before to after; and |after|^2 to the illumination. Only where there is double
 * precision. */
#define ARRAYS_correlate(X) A_FIELDS(X) A_E(X) A_EA(X) A_BEFORE(X) A_AFTER(X) A_SUMS(X) A_LIT(X)
KERNEL(correlate)
{
    NODE
    float ea[6], e[6], v[3], change[3];
    ea[0] = EA(0)[r];
    ea[1] = EA(1)[r];
    ea[2] = EA(2)[r];
    ea[3] = EA(3)[r];
    ea[4] = EA(4)[r];
    ea[5] = EA(5)[r];
    e[0] = E(0)[r];
    e[1] = E(1)[r];
    e[2] = E(2)[r];
    e[3] = E(3)[r];
    e[4] = E(4)[r];
    e[5] = E(5)[r];
    v[0] = F(0)[r];
    v[1] = F(1)[r];
    v[2] = F(2)[r];
    change[0] = AFTER(0)[r] - BEFORE(0)[r];
    change[1] = AFTER(1)[r] - BEFORE(1)[r];
    change[2] = AFTER(2)[r] - BEFORE(2)[r];
    correlate_terms(ARRAY(sums) + (LONG)8 * r, a.volume, a.free_surface && k == 0, ea, e, v,
                    change);
    const double x0 = AFTER(0)[r];
    double energy = x0 * x0;
    const double x1 = AFTER(1)[r];
    energy = energy + x1 * x1;
    const double x2 = AFTER(2)[r];
    energy = energy + x2 * x2;
    ARRAY(lit)[((LONG)k * a.n[1] + j) * a.n[0] + i] += energy;
}

/* The same at a few positions, for a Born run of hessian::hessian_block's: at padded
 * position term_index[t] (t below `to`), the strain rates of the fields' velocities, their
 * change since before[0] held them (three a position, which then takes them for the next
 * step), and the adjoint velocities and strain kept for step `row` in gathered (nine a
 * position), into sums (eight a position). A thread a position. */
#define ARRAYS_correlate_at(X) A_FIELDS(X) A_TERM_INDEX(X) A_GATHERED(X) A_BEFORE(X) A_SUMS(X)
KERNEL(correlate_at)
{
    const int t = GID(x);
    if (t >= a.to)
        return;
    const int p = ARRAY(term_index)[t];
    const int k = p / (a.padded[0] * a.padded[1]) - a.halo[2];
    float e[6], change[3];
    strain_rates(F(0), F(1), F(2), p, k, &a, e);
    GLOBAL float *before = BEFORE(0) + 3 * t;
    const float now[3] = {F(0)[p], F(1)[p], F(2)[p]};
    for (int q = 0; q < 3; q++) {
        change[q] = now[q] - before[q];
        before[q] = now[q];
    }
    GLOBAL const float *kept = ARRAY(gathered) + ((LONG)a.row * a.to + t) * 9;
    float v[3], ea[6];
    for (int q = 0; q < 3; q++)
        v[q] = kept[q];
    for (int q = 0; q < 6; q++)
        ea[q] = kept[3 + q];
    correlate_terms(ARRAY(sums) + (LONG)8 * t, a.volume, a.free_surface && k == 0, ea, e, v,
                    change);
}

/* correlate in a medium that attenuates (gradient::correlate_relaxed): kept is what the
 * adjoint run's relaxations have made of its strain, and its derivative with respect to each
 * 1/Q, and e the forward step's plain strain rates, dz vz on a free surface the one the step
 * fixed there. The normal strains come apart as the update takes them: the dilatations for
 * the bulk modulus (sums' fifth), the deviators for twice the shear modulus (its fourth), the
 * same on a free surface. The derivatives' terms go into lost: the bulk modulus's, the
 * deviators', the three shears'. */
#define ARRAYS_correlate_relaxed(X)  \
    A_FIELDS(X) A_E(X) A_BEFORE(X) A_AFTER(X) A_SUMS(X) A_LIT(X) A_KEPT(X) A_LOST(X)
KERNEL(correlate_relaxed)
{
    NODE
    const int surface = a.free_surface && k == 0;
    const double w_normal = a.volume * (surface ? 0.5 : 1.0);
    const double w_xy = w_normal, w_xz = a.volume, w_yz = a.volume;
    const double exx = E(0)[r], eyy = E(1)[r], ezz = E(2)[r];
    const double exy = E(3)[r], exz = E(4)[r], eyz = E(5)[r];
    const double theta = exx + eyy + ezz;
    GLOBAL const float *kept = ARRAY(kept) + (LONG)12 * r;
    GLOBAL Wide *sum = ARRAY(sums) + (LONG)8 * r;
    GLOBAL Wide *lost = ARRAY(lost) + (LONG)5 * r;
    sum[3] += -w_normal * ((double)kept[1] * (exx - ezz) + (double)kept[2] * (eyy - ezz));
    sum[4] += -w_normal * (double)kept[0] * theta;
    sum[5] += -w_xy * (double)kept[3] * exy;
    sum[6] += -w_xz * (double)kept[4] * exz;
    sum[7] += -w_yz * (double)kept[5] * eyz;
    lost[0] += -w_normal * (double)kept[6] * theta;
    lost[1] += -w_normal * ((double)kept[7] * (exx - ezz) + (double)kept[8] * (eyy - ezz));
    lost[2] += -w_xy * (double)kept[9] * exy;
    lost[3] += -w_xz * (double)kept[10] * exz;
    lost[4] += -w_yz * (double)kept[11] * eyz;
    sum[0] += (double)F(0)[r] * (double)(AFTER(0)[r] - BEFORE(0)[r]);
    sum[1] += (double)F(1)[r] * (double)(AFTER(1)[r] - BEFORE(1)[r]);
    sum[2] += (double)F(2)[r] * (double)(AFTER(2)[r] - BEFORE(2)[r]);
    const double x0 = AFTER(0)[r];
    double energy = x0 * x0;
    const double x1 = AFTER(1)[r];
    energy = energy + x1 * x1;
    const double x2 = AFTER(2)[r];
    energy = energy + x2 * x2;
    ARRAY(lit)[((LONG)k * a.n[1] + j) * a.n[0] + i] += energy;
}

/* The same at a few positions, for a Born run of hessian::hessian_block's column
 * (gradient::correlate_relaxed_at), as correlate_at has correlate's: gathered holds, nine a
 * position, the adjoint velocities and what the adjoint run's relaxations had made of its
 * strain, and kept that's derivative with respect to 1/Q, six a position (the dilatation's,
 * the three shears', the xx and yy deviators': gradient::LOSSY); into sums, eight a
 * position, and lost, five a position. On a free surface dz vz is the one the Born step
 * noted. */
#define ARRAYS_correlate_relaxed_at(X)                                                    \
    A_FIELDS(X) A_TERM_INDEX(X) A_GATHERED(X) A_BEFORE(X) A_SUMS(X) A_KEPT(X) A_NOTED(X)  \
    A_LOST(X)
KERNEL(correlate_relaxed_at)
{
    const int t = GID(x);
    if (t >= a.to)
        return;
    const int p = ARRAY(term_index)[t];
    const int k = p / (a.padded[0] * a.padded[1]) - a.halo[2];
    const int surface = a.free_surface && k == 0;
    float e[6], change[3];
    strain_rates(F(0), F(1), F(2), p, k, &a, e);
    if (surface && a.note) {
        const int i = p % a.padded[0] - a.halo[0];
        const int j = p / a.padded[0] % a.padded[1] - a.halo[1];
        e[2] = ARRAY(noted)[j * a.n[0] + i];
    }
    GLOBAL float *before = BEFORE(0) + 3 * t;
    const float now[3] = {F(0)[p], F(1)[p], F(2)[p]};
    for (int q = 0; q < 3; q++) {
        change[q] = now[q] - before[q];
        before[q] = now[q];
    }
    GLOBAL const float *adjoint = ARRAY(gathered) + ((LONG)a.row * a.to + t) * 9;
    GLOBAL const float *lossy = ARRAY(kept) + ((LONG)a.row * a.to + t) * 6;
    GLOBAL Wide *sum = ARRAY(sums) + (LONG)8 * t;
    GLOBAL Wide *lost = ARRAY(lost) + (LONG)5 * t;
    const double w_normal = a.volume * (surface ? 0.5 : 1.0);
    const double w_shear[3] = {w_normal, a.volume, a.volume};
    const double exx = e[0], eyy = e[1], ezz = e[2];
    const double theta = exx + eyy + ezz;
    sum[3] += -w_normal * ((double)adjoint[4] * (exx - ezz) + (double)adjoint[5] * (eyy - ezz));
    sum[4] += -w_normal * (double)adjoint[3] * theta;
    lost[0] += -w_normal * (double)lossy[0] * theta;
    lost[1] += -w_normal * ((double)lossy[4] * (exx - ezz) + (double)lossy[5] * (eyy - ezz));
    for (int c = 0; c < 3; c++) {
        sum[5 + c] += -w_shear[c] * (double)adjoint[6 + c] * (double)e[3 + c];
        lost[2 + c] += -w_shear[c] * (double)lossy[1 + c] * (double)e[3 + c];
    }
    for (int c = 0; c < 3; c++)
        sum[c] += (double)adjoint[c] * (double)change[c];
}
#endif

/* The Born run of hessian::hessian_block's column at a few positions (born::add_velocity_at
 * with which 0, born::add_stress_at with 1): at padded position term_index[t] (t below
 * `to`), the material's change there in m[0] (eight a position: dB/B for vx, vy and vz, the
 * changes of l2m and lam, then of the three shear moduli) times the forward run's values
 * kept for step `row` in values (nine a position: the velocities' change over the step,
 * then the strain rates). The CPU's add_stress_at then zeroes szz on the free surface,
 * which the stress update has just done. A thread a position. */
#define ARRAYS_scatter_at(X) A_FIELDS(X) A_MATERIAL(X) A_TERM_INDEX(X) A_VALUES(X)
KERNEL(scatter_at)
{
    const int t = GID(x);
    if (t >= a.to)
        return;
    const int p = ARRAY(term_index)[t];
    GLOBAL const float *m = M(0) + 8 * t;
    GLOBAL const float *u = ARRAY(values) + ((LONG)a.row * a.to + t) * 9;
    if (a.which == 0) {
        F(0)[p] += m[0] * u[0];
        F(1)[p] += m[1] * u[1];
        F(2)[p] += m[2] * u[2];
        return;
    }
    const float l2m = m[3], lam = m[4];
    const float exx = u[3], eyy = u[4], ezz = u[5];
    if (a.free_surface && p / (a.padded[0] * a.padded[1]) == a.halo[2]) {
        F(3)[p] += l2m * exx + lam * eyy;
        F(4)[p] += l2m * eyy + lam * exx;
    } else {
        F(3)[p] += l2m * exx + lam * (eyy + ezz);
        F(4)[p] += l2m * eyy + lam * (exx + ezz);
        F(5)[p] += l2m * ezz + lam * (exx + eyy);
    }
    F(6)[p] += m[5] * u[6];
    F(7)[p] += m[6] * u[7];
    F(8)[p] += m[7] * u[8];
}

/* Copies the velocities, the whole padded arrays, into v: a thread a value. */
#define ARRAYS_copy(X) A_FIELDS(X) A_V(X)
KERNEL(copy)
{
    const LONG t = GID64(x);
    if (t >= (LONG)a.padded[0] * a.padded[1] * a.padded[2])
        return;
    V(0)[t] = F(0)[t];
    V(1)[t] = F(1)[t];
    V(2)[t] = F(2)[t];
}

/* The Born run's sources with the velocities (born::MaterialChange::add_velocity): the
 * change of the material in m, as the material's bx, by and bz sit (dB/B), times another
 * run's velocities' change over its step, after minus before; a thread a value of the whole
 * padded arrays. */
#define ARRAYS_scatter_velocity(X) A_FIELDS(X) A_MATERIAL(X) A_BEFORE(X) A_AFTER(X)
KERNEL(scatter_velocity)
{
    const LONG t = GID64(x);
    if (t >= (LONG)a.padded[0] * a.padded[1] * a.padded[2])
        return;
    F(0)[t] += M(0)[t] * (AFTER(0)[t] - BEFORE(0)[t]);
    F(1)[t] += M(1)[t] * (AFTER(1)[t] - BEFORE(1)[t]);
    F(2)[t] += M(2)[t] * (AFTER(2)[t] - BEFORE(2)[t]);
}

/* And with the stresses (MaterialChange::add_stress): the moduli's change in m, as the
 * material's sit, times the strain rates e. On the free surface's plane the plane-stress
 * moduli's change acts on exx and eyy alone, and szz stays zero at its nodes. */
#define ARRAYS_scatter_stress(X) A_FIELDS(X) A_MATERIAL(X) A_E(X)
KERNEL(scatter_stress)
{
    const LONG t = GID64(x);
    const LONG plane = (LONG)a.padded[0] * a.padded[1];
    if (t >= plane * a.padded[2])
        return;
    const float lam = M(3)[t], l2m = M(4)[t];
    const float exx = E(0)[t], eyy = E(1)[t], ezz = E(2)[t];
    if (a.free_surface && t / plane == a.halo[2]) {
        F(3)[t] += l2m * exx + lam * eyy;
        F(4)[t] += l2m * eyy + lam * exx;
        const int i = (int)(t % a.padded[0]) - a.halo[0];
        const int j = (int)(t / a.padded[0] % a.padded[1]) - a.halo[1];
        if (i >= 0 && i < a.n[0] && j >= 0 && j < a.n[1])
            F(5)[t] = 0.0f;
    } else {
        F(3)[t] += l2m * exx + lam * (eyy + ezz);
        F(4)[t] += l2m * eyy + lam * (exx + ezz);
        F(5)[t] += l2m * ezz + lam * (exx + eyy);
    }
    F(6)[t] += M(5)[t] * E(3)[t];
    F(7)[t] += M(6)[t] * E(4)[t];
    F(8)[t] += M(7)[t] * E(5)[t];
}

/* Solver::hold_surface at the free surface's node r, (i, j) of its plane, whose moduli are
 * lam and l2m: szz stays as it is, and what it would have gained, pull, is taken up by the
 * ezz that cancels it, through the node's relaxations at once; a run that keeps its relaxed
 * strain keeps that, and one that notes dz vz there adds it. */
#define HOLD_SURFACE(r, i, j, lam, l2m, pull) \
    if ((pull) != 0.0f) { \
        const float sb = LOSS(0)[r], ss = LOSS(1)[r]; \
        const int len = a.n[0] * a.n[1] * a.n[2]; \
        const int at = (j) * a.n[0] + (i); \
        AtOnce o; \
        at_once(lam, l2m, sb, ss, &a, &o); \
        const float zz = held(&o, pull, 0.0f); \
        take_strain(F(3) + (r), F(4) + (r), F(5) + (r), PSI_Q(0) + at, PSI_Q(1) + at, \
                    PSI_Q(2) + at, ARRAY(kept) + (a.keep ? (LONG)12 * (r) : 0), len, sb, ss, \
                    0.0f, 0.0f, zz, 1, &o, &a); \
        if (a.note) \
            ARRAY(noted)[at] += zz; \
    }

/* The Born run's sources with the stresses in a medium that attenuates
 * (born::MaterialChange::add_relaxed_stress): the moduli's change times what the other run's
 * relaxations made of its step's strain rates, and the moduli times their 1/Q's change times
 * that's derivative with respect to 1/Q (moved, stepped). The normal stresses take them as
 * the update does, the bulk modulus's with the dilatation and twice the shear modulus's with
 * the deviators, whose 1/Q, 1/Qs, changes only where the quality factors do. On the free
 * surface szz stays as it is (HOLD_SURFACE). */
#define ARRAYS_scatter_relaxed(X)                                                     \
    A_FIELDS(X) A_MATERIAL(X) A_LOSS(X) A_PSI_Q(X) A_KEPT(X) A_NOTED(X) A_STEPPED(X)  \
    A_MOVED(X)
KERNEL(scatter_relaxed)
{
    NODE
    GLOBAL const float *d = ARRAY(moved) + (LONG)10 * r;
    GLOBAL const float *of = ARRAY(stepped) + (LONG)12 * r;
    const float lam = M(3)[r], l2m = M(4)[r];
    const float two_mu = l2m - lam;
    const float kappa = two_mu * THIRD + lam;
    const float d_two_mu = d[1] - d[0];
    const float d_kappa = d_two_mu * THIRD + d[0];
    const float pressure = d_kappa * of[0] + kappa * (d[5] * of[6]);
    float x = d_two_mu * of[1], y = d_two_mu * of[2];
    if (d[9] != 0.0f) {
        x += two_mu * (d[9] * of[7]);
        y += two_mu * (d[9] * of[8]);
    }
    F(3)[r] += x + pressure;
    F(4)[r] += y + pressure;
    F(6)[r] += d[2] * of[3] + M(5)[r] * (d[6] * of[9]);
    F(7)[r] += d[3] * of[4] + M(6)[r] * (d[7] * of[10]);
    F(8)[r] += d[4] * of[5] + M(7)[r] * (d[8] * of[11]);
    const float pull = pressure - (x + y);
    if (!(a.free_surface && k == 0)) {
        F(5)[r] += pull;
        return;
    }
    HOLD_SURFACE(r, i, j, lam, l2m, pull)
}

/* The same at a few positions, for a Born run of hessian::hessian_block's column
 * (born::add_relaxed_stress_at): at padded position term_index[t] (t below `to`), the change
 * there in moved (thirteen a position: scatter_at's eight, then the change of 1/Q of the
 * bulk modulus, of the three shear moduli and of the shear modulus's own at the node) times
 * what the forward run kept for step `row`: in values its nine a position, the strain rates
 * as its relaxations made them, and in stepped that's derivative with respect to 1/Q, six a
 * position (the dilatation's, the three shears', the xx and yy deviators'). A thread a
 * position. */
#define ARRAYS_scatter_relaxed_at(X)                                                      \
    A_FIELDS(X) A_MATERIAL(X) A_TERM_INDEX(X) A_VALUES(X) A_LOSS(X) A_PSI_Q(X) A_KEPT(X)  \
    A_NOTED(X) A_STEPPED(X) A_MOVED(X)
KERNEL(scatter_relaxed_at)
{
    const int t = GID(x);
    if (t >= a.to)
        return;
    const int p = ARRAY(term_index)[t];
    GLOBAL const float *d = ARRAY(moved) + 13 * t;
    GLOBAL const float *u = ARRAY(values) + ((LONG)a.row * a.to + t) * 9;
    GLOBAL const float *lost = ARRAY(stepped) + ((LONG)a.row * a.to + t) * 6;
    const float lam = M(3)[p], l2m = M(4)[p];
    const float two_mu = l2m - lam;
    const float kappa = two_mu * THIRD + lam;
    const float d_two_mu = d[3] - d[4];
    const float d_kappa = d_two_mu * THIRD + d[4];
    const float pressure = d_kappa * u[3] + kappa * (d[8] * lost[0]);
    float x = d_two_mu * u[4], y = d_two_mu * u[5];
    if (d[12] != 0.0f) {
        x += two_mu * (d[12] * lost[4]);
        y += two_mu * (d[12] * lost[5]);
    }
    F(3)[p] += x + pressure;
    F(4)[p] += y + pressure;
    F(6)[p] += d[5] * u[6] + M(5)[p] * (d[9] * lost[1]);
    F(7)[p] += d[6] * u[7] + M(6)[p] * (d[10] * lost[2]);
    F(8)[p] += d[7] * u[8] + M(7)[p] * (d[11] * lost[3]);
    const float pull = pressure - (x + y);
    if (!(a.free_surface && p / (a.padded[0] * a.padded[1]) == a.halo[2])) {
        F(5)[p] += pull;
        return;
    }
    const int i = p % a.padded[0] - a.halo[0];
    const int j = p / a.padded[0] % a.padded[1] - a.halo[1];
    HOLD_SURFACE(p, i, j, lam, l2m, pull)
}

/* The second derivative with respect to 1/Q of a cubic c in it, at s. */
INLINE float curve(const float *c, float s)
{
    return (6.0f * c[2]) * s + 2.0f * c[1];
}

/* What the second derivative with respect to 1/Q of a relaxation makes of a step's strain
 * rate (born::curved_loss): from what the relaxation itself made of it, `relaxed`, and the
 * mechanisms' memory of that strain at the node as the step left it, psi; s is the modulus's
 * 1/Q there. */
INLINE float curved_loss(GLOBAL const float *psi, int len, float s, float relaxed,
                         const Args *a)
{
    float memory = 0.0f, curved = 0.0f;
    for (int m = 0; m < MECHANISMS_OF(a); m++) {
        const float of = psi[m * len];
        memory += of;
        const float weight = cubic(a->qa + 3 * m, s);
        if (weight != 0.0f)
            curved += curve(a->qa + 3 * m, s) / weight * of;
    }
    const float e = (relaxed - memory) / (1.0f + cubic(a->qk, s));
    return curve(a->qk, s) * e + curved;
}

/* For the change of an adjoint run in a medium that attenuates
 * (born::MaterialChange::add_loss_change): adds to what that run keeps of its relaxations
 * (kept) the share the change of 1/Q (moved) has in what the adjoint run's step kept
 * (stepped): the relaxations' sum gains the change times its derivative with respect to 1/Q,
 * and that derivative the change times the second, from the adjoint run's memory, which
 * psi_q names here. The bulk modulus's at the node and the shear modulus's where sxy, sxz
 * and syz are; a node's own shear modulus's, with the deviators, where the quality factors
 * change. */
#define LOSS_CHANGE(q, c, s, psi) \
    if (d[q] != 0.0f) { \
        total[c] += d[q] * step[6 + c]; \
        total[6 + c] += d[q] * curved_loss(psi + at, len, s[r], step[c], &a); \
    }
#define ARRAYS_loss_change(X) A_LOSS(X) A_PSI_Q(X) A_KEPT(X) A_STEPPED(X) A_MOVED(X)
KERNEL(loss_change)
{
    NODE
    const int len = a.n[0] * a.n[1] * a.n[2];
    const int at = (k * a.n[1] + j) * a.n[0] + i;
    GLOBAL const float *d = ARRAY(moved) + (LONG)10 * r + 5;
    GLOBAL const float *step = ARRAY(stepped) + (LONG)12 * r;
    GLOBAL float *total = ARRAY(kept) + (LONG)12 * r;
    LOSS_CHANGE(0, 0, LOSS(0), PSI_Q(0))
    LOSS_CHANGE(1, 3, LOSS(2), PSI_Q(3))
    LOSS_CHANGE(2, 4, LOSS(3), PSI_Q(4))
    LOSS_CHANGE(3, 5, LOSS(4), PSI_Q(5))
    LOSS_CHANGE(4, 1, LOSS(1), PSI_Q(1))
    LOSS_CHANGE(4, 2, LOSS(1), PSI_Q(2))
}

/* Adds what a run's relaxations made of its last step alone (stepped) to their sum over its
 * steps (kept), Relaxed::add: a thread a padded node. */
#define ARRAYS_accumulate(X) A_KEPT(X) A_STEPPED(X)
KERNEL(accumulate)
{
    const LONG t = GID64(x);
    if (t >= (LONG)a.padded[0] * a.padded[1] * a.padded[2])
        return;
    GLOBAL float *total = ARRAY(kept) + 12 * t;
    GLOBAL const float *step = ARRAY(stepped) + 12 * t;
    for (int c = 0; c < 12; c++)
        total[c] += step[c];
}

/* Tells whether the structure arrived as it was sent: its size and its last members. */
#define ARRAYS_layout(X) A_PEAK(X)
KERNEL(layout)
{
    if (GID(x) != 0)
        return;
    ARRAY(peak)[0] = (float)sizeof(Args);
    ARRAY(peak)[1] = (float)a.check;
    ARRAY(peak)[2] = a.sign;
    ARRAY(peak)[3] = a.qk[2];
}

#ifdef __cplusplus
}
#endif
