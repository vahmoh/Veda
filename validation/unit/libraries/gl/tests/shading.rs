// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What shaders compute on a GPU, whose driver compiles them from what
//! `glsl::tgsi` writes, against what the software renderer's interpreter
//! does: every operation and built-in function, on numbers of all kinds, and
//! every lookup in a texture, in both stages.
//!
//! With `GL_TEST_BACKEND`: software alone has nothing to compare itself to.
//! On virgl the driver is the host's, and not Veda's to test, so that there
//! are only the lookups there. (Mesa's for Intel's GPUs, unpatched, computes
//! some of the expressions wrong and never ends compiling one: see `mesa` in
//! `implementation/ports/README.md`.)

use std::format;
use std::println;
use std::string::String;

use super::*;

/// How far a result may be from the interpreter's: in all, or of the result
/// where that is above one.
type Tolerance = f64;

/// The same bits (but for the sign of a zero, and which NaN).
const EXACT: Tolerance = 0.0;
/// What rounding and dividing by a reciprocal leave.
const ROUNDED: Tolerance = 2e-6;
/// Between a texel of eight bits and the next is a thousand times this.
const TEXEL: Tolerance = 4e-6;
/// What GPUs give up of exponentials, logarithms and angles.
const CLOSE: Tolerance = 3e-4;

/// Functions the expressions call, for statements of every kind.
const FUNCTIONS: &str = "
vec4 fraction(vec4 x) { vec4 whole; return modf(x, whole); }
vec4 whole(vec4 x) { vec4 whole; modf(x, whole); return whole; }
int steps(int x) {
    int n = 0;
    for (int k = 0; k < 40; k++) {
        if (x <= 1) break;
        if ((x & 1) == 1) { x = 3 * x + 1; n += 2; continue; }
        x >>= 1;
        n++;
    }
    return n;
}
int chosen(int x) {
    switch (x & 7) {
    case 0: return 5;
    case 1: x += 2;
    case 2: x *= 3; break;
    case 5:
    default: x = -x;
    case 3: x ^= 21;
    }
    return x;
}
float folded(vec4 v, int from) {
    float a[6];
    for (int k = 0; k < 6; k++) a[k] = v[k & 3] * float(k);
    float s = 0.0;
    int k = from & 3;
    do { s += a[k] * a[(k + 2) % 6]; } while (k++ < 5);
    return s;
}
bool stirred(int x) {
    int n = 0;
    bool r = (x > 0 && n++ < 5) || n-- == 0;
    return r ^^ (n == 1);
}
int nested(ivec4 x) {
    int s = 0;
    for (int a = 0; a < 4; a++) {
        for (int b = a; b < 4; b++) {
            if (x[b] > x[a]) { s += b; if (s > 7) break; } else if (x[b] == x[a]) continue;
            s = s * 2 + a;
        }
        while (s > 30) s -= 7;
    }
    return s;
}
int below_one(float x) {
    if (uint(abs(x)) == 0u) return 1;
    return 2;
}
int positive(int x) {
    if (x > 0) return 1;
    return 2;
}
ivec4 inverted(ivec4 x) {
    int n = (x.x & 3) + 1;
    for (int k = 0; k < n; k++) x = ~(x & x.yzwx);
    return x;
}
int limited(int x) {
    int n = x & 3;
    for (int k = 0; k < 2; k++) {
        n += k;
        if (k > 0x7FFFFFFF) break;
    }
    return n;
}
ivec4 converted(ivec4 x) {
    vec4 f = vec4(0.0);
    int n = (x.x & 3) + 1;
    for (int k = 0; k < n; k++) {
        f = vec4((x >> 8) & 255);
        x = x.yzwx + ivec4(f);
    }
    return x ^ ivec4(f);
}
";

/// Expressions, by their type, of what each vertex or pixel is given: `f`,
/// any floats; `n`, between -1 and 1; `p`, positive; `i` and `u`, integers.
const EXPRESSIONS: &[(&str, &str, Tolerance)] = &[
    ("vec4", "-f", EXACT),
    ("vec4", "abs(f)", EXACT),
    ("vec4", "-abs(f)", EXACT),
    ("vec4", "sign(f)", EXACT),
    ("vec4", "floor(f)", EXACT),
    ("vec4", "ceil(f)", EXACT),
    ("vec4", "trunc(f)", EXACT),
    ("vec4", "round(f + 0.1)", EXACT),
    ("vec4", "roundEven(f)", EXACT),
    ("vec4", "fract(f)", ROUNDED),
    ("vec4", "fraction(f)", ROUNDED),
    ("vec4", "whole(f)", EXACT),
    ("vec4", "f + f.wzyx", EXACT),
    ("vec4", "f - p", EXACT),
    ("vec4", "f * n", EXACT),
    ("vec4", "f * n + p", ROUNDED),
    ("vec4", "f / p", ROUNDED),
    ("vec4", "1.0 / p", ROUNDED),
    ("vec4", "min(f, p)", EXACT),
    ("vec4", "max(f, n)", EXACT),
    ("vec4", "clamp(f, -p, p)", EXACT),
    ("vec4", "mix(f, p, n * 0.5 + 0.5)", ROUNDED),
    ("vec4", "mix(f, p, lessThan(f, n))", EXACT),
    ("vec4", "step(n, f)", EXACT),
    ("vec4", "smoothstep(-1.0, 1.0, f)", ROUNDED),
    ("vec4", "smoothstep(-p, p, n)", ROUNDED),
    ("vec4", "mod(f + 0.123, 1.5)", 1e-5),
    ("vec4", "radians(f)", ROUNDED),
    ("vec4", "degrees(n)", ROUNDED),
    ("vec4", "sqrt(p)", ROUNDED),
    ("vec4", "inversesqrt(p)", ROUNDED),
    ("vec4", "exp(n * 5.0)", CLOSE),
    ("vec4", "log(p)", CLOSE),
    ("vec4", "exp2(n * 9.0)", CLOSE),
    ("vec4", "log2(p)", CLOSE),
    ("vec4", "pow(p, n * 3.0)", CLOSE),
    ("vec4", "sin(n * 3.14159)", CLOSE),
    ("vec4", "cos(n * 3.14159)", CLOSE),
    ("vec4", "sin(f)", 2e-3),
    ("vec4", "cos(f)", 2e-3),
    ("vec4", "tan(n)", CLOSE),
    ("vec4", "asin(n)", CLOSE),
    ("vec4", "acos(n)", CLOSE),
    ("vec4", "atan(f)", CLOSE),
    ("vec4", "atan(f + 0.01, p)", CLOSE),
    ("vec4", "atan(f + 0.01, -p)", CLOSE),
    ("vec4", "sinh(n * 4.0)", CLOSE),
    ("vec4", "cosh(n * 4.0)", CLOSE),
    ("vec4", "tanh(f)", CLOSE),
    ("vec4", "asinh(f)", CLOSE),
    ("vec4", "acosh(p + 1.0)", CLOSE),
    ("vec4", "atanh(n * 0.9)", CLOSE),
    ("bvec4", "isnan(f)", EXACT),
    ("bvec4", "isinf(f)", EXACT),
    ("bvec4", "isnan(uintBitsToFloat(u | 0x7F800001u))", EXACT),
    ("bvec4", "isinf(uintBitsToFloat((u & 0x80000000u) | 0x7F800000u))", EXACT),
    ("float", "length(f)", ROUNDED),
    ("float", "length(f.x)", ROUNDED),
    ("float", "distance(f.xyz, p.xyz)", ROUNDED),
    ("float", "dot(f, n)", 1e-5),
    ("float", "dot(f.xy, n.zw)", 1e-5),
    ("vec3", "cross(p.xyz, n.xyz)", 1e-4),
    ("vec4", "normalize(p)", ROUNDED),
    ("vec3", "normalize(p.zyx)", ROUNDED),
    ("vec4", "faceforward(f, n, p)", EXACT),
    ("vec3", "reflect(n.xyz, normalize(p.xyz))", 1e-5),
    ("vec3", "refract(normalize(p.xyz), -normalize(p.zxy), 0.5)", 1e-5),
    ("bvec4", "lessThan(f, n)", EXACT),
    ("bvec4", "lessThanEqual(f, vec4(1.0))", EXACT),
    ("bvec4", "greaterThan(f, n)", EXACT),
    ("bvec4", "greaterThanEqual(f, vec4(1.0))", EXACT),
    ("bvec4", "equal(f, vec4(1.0, 0.0, -1.0, 0.5))", EXACT),
    ("bvec4", "notEqual(f, vec4(1.0, 0.0, -1.0, 0.5))", EXACT),
    ("bvec4", "not(lessThan(f, n))", EXACT),
    ("bool", "any(lessThan(f, vec4(-5.0)))", EXACT),
    ("bool", "all(lessThan(f, vec4(5.0)))", EXACT),
    ("bool", "f.x < n.x == f.y < n.y", EXACT),
    ("bool", "f.xy == trunc(f.xy) || f != floor(f)", EXACT),
    ("vec4", "f.x < n.x ? f : p", EXACT),
    ("vec4", "mat4(f, n, p, f.wxyz) * n", 1e-4),
    ("vec4", "n * mat4(f, n, p, f.wxyz)", 1e-4),
    ("vec4", "(mat4(f, n, p, n) * mat4(n, p, f, n))[2]", 1e-4),
    ("vec3", "transpose(mat4x3(f, n, p))[1].xyz", EXACT),
    ("vec3", "outerProduct(f.xyz, n.xyz)[1]", EXACT),
    ("vec3", "matrixCompMult(mat3(f.xyz, n.xyz, p.xyz), mat3(n.xyz, p.xyz, n.zyx))[2]", EXACT),
    ("float", "determinant(mat2(p.x + 5.0, n.x, n.y, p.y + 5.0))", 1e-5),
    ("float", "determinant(mat3(p.xyz, n.xyz, f.xyz) + mat3(9.0))", 1e-3),
    ("float", "determinant(mat4(n, n.yzwx, n.wzyx, n.zwxy) + mat4(9.0))", 1e-3),
    ("vec2", "inverse(mat2(p.x + 5.0, n.x, n.y, p.y + 5.0))[1]", 1e-5),
    ("vec3", "inverse(mat3(n.xyz, n.yzw, n.zyx) + mat3(9.0))[2]", 1e-5),
    ("vec4", "inverse(mat4(n, n.yzwx, n.wzyx, n.zwxy) + mat4(9.0))[i.x & 3]", 1e-5),
    ("float", "mat4(f, n, p, f.wxyz)[i.x & 3][i.y & 3]", EXACT),
    ("float", "f[i.z & 3]", EXACT),
    ("float", "folded(n, i.x)", 1e-4),
    ("ivec4", "-i", EXACT),
    ("ivec4", "~i", EXACT),
    ("ivec4", "abs(i)", EXACT),
    ("ivec4", "sign(i)", EXACT),
    ("ivec4", "i + i.wzyx", EXACT),
    ("ivec4", "i - i.yzwx", EXACT),
    ("ivec4", "i * i.wzyx", EXACT),
    ("ivec4", "i / ((i.yzwx & 0xFFFF) + 1)", EXACT),
    ("ivec4", "i / -((i.yzwx & 0xFF) + 2)", EXACT),
    ("ivec4", "(i & 0x7FFFFFFF) / ((i.yzwx & 0x7FFFFFFF) | 1)", EXACT),
    ("ivec4", "(i & 0x7FFFFFFF) % ((i.yzwx & 0xFFF) + 1)", EXACT),
    ("ivec4", "i << (i.yzwx & 31)", EXACT),
    ("ivec4", "i >> (i.yzwx & 31)", EXACT),
    ("ivec4", "(i & i.wzyx) | (i.yzwx ^ 0x5A5A5A5A)", EXACT),
    ("ivec4", "min(i, i.wzyx)", EXACT),
    ("ivec4", "max(i, i.wzyx)", EXACT),
    ("ivec4", "clamp(i, -100, 1000)", EXACT),
    ("bvec4", "lessThan(i, i.wzyx)", EXACT),
    ("bvec4", "greaterThanEqual(i, i.wzyx)", EXACT),
    ("bvec4", "equal(i, i.yzwx)", EXACT),
    ("int", "steps(i.x & 0x3FF)", EXACT),
    ("int", "chosen(i.y & 0xFFFF)", EXACT),
    ("int", "nested(i)", EXACT),
    ("bool", "stirred(i.z)", EXACT),
    // What Mesa's compiler for Intel's GPUs got wrong, each until a patch of
    // ours (`implementation/ports/mesa`).
    ("int", "below_one(f.x)", EXACT),
    ("int", "positive(~i.x)", EXACT),
    ("ivec4", "inverted(i)", EXACT),
    ("ivec4", "converted(i)", EXACT),
    ("uvec4", "min(u * 0xAAAAAAAAu, 0xFFFFFF00u)", EXACT),
    // It never finished with this one.
    ("int", "limited(i.x)", EXACT),
    // Undefined in OpenGL ES, but C's everywhere: the remainder of a
    // negative number. And the smallest number over -1, which is any number
    // but must not end the renderer.
    ("ivec4", "i % 7", EXACT),
    ("ivec4", "i.yzwx % (i | 1)", EXACT),
    ("bvec4", "equal(i.yzwx / (i | 1), ivec4(0))", EXACT),
    ("uvec4", "-u", EXACT),
    ("uvec4", "u + u.wzyx", EXACT),
    ("uvec4", "u * u.yzwx", EXACT),
    ("uvec4", "u / (u.yzwx | 1u)", EXACT),
    ("uvec4", "u / 7u", EXACT),
    ("uvec4", "u % ((u.yzwx & 0xFFFFu) + 1u)", EXACT),
    ("uvec4", "u % 10u", EXACT),
    ("uvec4", "u << (u.yzwx & 31u)", EXACT),
    ("uvec4", "u >> (u.yzwx & 31u)", EXACT),
    ("uvec4", "min(u, u.wzyx)", EXACT),
    ("uvec4", "max(u, u.wzyx)", EXACT),
    ("bvec4", "lessThan(u, u.wzyx)", EXACT),
    ("bvec4", "lessThanEqual(u, u.wzyx)", EXACT),
    ("ivec4", "ivec4(f)", EXACT),
    ("uvec4", "uvec4(p)", EXACT),
    ("vec4", "vec4(i)", ROUNDED),
    ("vec4", "vec4(u)", ROUNDED),
    ("bvec4", "bvec4(i & 1)", EXACT),
    ("bvec4", "bvec4(trunc(f))", EXACT),
    ("vec4", "vec4(lessThan(f, n))", EXACT),
    ("ivec4", "ivec4(lessThan(f, n))", EXACT),
    ("uvec4", "uvec4(i)", EXACT),
    ("ivec4", "ivec4(u)", EXACT),
    ("ivec4", "floatBitsToInt(f)", EXACT),
    ("vec4", "intBitsToFloat((i & 0x3FFFFFFF) | 0x30000000)", EXACT),
    ("uint", "packHalf2x16(f.xy)", EXACT),
    ("uint", "packHalf2x16(n.xy * 1e-5)", EXACT),
    ("uint", "packHalf2x16(p.xy * 3e5)", EXACT),
    ("vec2", "unpackHalf2x16(u.x)", EXACT),
    ("uint", "packSnorm2x16(n.xy * 1.2)", EXACT),
    ("vec2", "unpackSnorm2x16(u.x)", ROUNDED),
    ("uint", "packUnorm2x16(n.xy * 1.2)", EXACT),
    ("vec2", "unpackUnorm2x16(u.y)", ROUNDED),
];

/// The samplers of the lookups, each at the unit of its place here, whose
/// textures [`textures`] makes; and where the lookups look. `at(16, k)` is in
/// the middle of one of 16 texels, and on the lower levels as far from a
/// texel's edge as it can be; at most half the texture beyond its ends.
/// Gradients of `apart(16, i)` along 16 texels make the level `level(i)`.
const SAMPLERS: &str = "
uniform highp sampler2D plain;
uniform highp isampler2D signs;
uniform highp usampler2D counts;
uniform highp sampler3D volume;
uniform highp samplerCube cube;
uniform highp sampler2DArray layers;
uniform highp sampler2DShadow depth;
uniform highp samplerCubeShadow cube_depth;
uniform highp sampler2DArrayShadow layers_depth;
float at(int n, int k) { return (float(k & (2 * n - 1)) + 0.5) / float(n) - 0.5; }
vec2 at2(ivec4 i) { return vec2(at(16, i.x), at(8, i.y)); }
vec3 at3(ivec4 i) { return vec3(at(8, i.x), at(16, i.y), at(4, i.z)); }
vec3 towards(ivec4 i) {
    vec2 c = vec2(float(i.x & 7), float(i.y & 7)) / 4.0 - 0.875;
    vec3 d = vec3(c.x, 1.0, c.y);
    d = (i.z & 3) == 0 ? d.yxz : (i.z & 3) == 1 ? d.xzy : d;
    return (i.w & 1) == 0 ? d : -d;
}
vec3 above(ivec4 i) { return towards(ivec4(i.xy, 1, 0)); }
vec3 in_layer(ivec4 i) { return vec3(at2(i), float(i.z & 7) - 1.2); }
float level(ivec4 i) { return float(i.w & 7) * 0.6 - 0.2; }
float apart(int n, ivec4 i) { return exp2(level(i)) / float(n); }
float reference(ivec4 i) { return (float((i.x >> 4) & 15) + 0.5) / 16.0; }
";

/// Lookups in the textures of [`SAMPLERS`], in both stages.
const LOOKUPS: &[(&str, &str, Tolerance)] = &[
    ("vec4", "texture(plain, at2(i))", TEXEL),
    ("ivec4", "texture(signs, at2(i))", EXACT),
    ("uvec4", "texture(counts, at2(i))", EXACT),
    ("vec4", "texture(volume, at3(i))", TEXEL),
    ("vec4", "texture(cube, towards(i))", TEXEL),
    ("vec4", "texture(layers, in_layer(i))", TEXEL),
    ("float", "texture(depth, vec3(at2(i), reference(i)))", EXACT),
    ("float", "texture(cube_depth, vec4(towards(i), reference(i)))", EXACT),
    ("float", "texture(layers_depth, vec4(in_layer(i), reference(i)))", EXACT),
    ("vec4", "textureProj(plain, vec3(at2(i), 1.0) * p.x)", TEXEL),
    ("vec4", "textureProj(plain, vec4(at2(i), f.x, 1.0) * p.x)", TEXEL),
    ("vec4", "textureProj(volume, vec4(at3(i), 1.0) * p.x)", TEXEL),
    ("float", "textureProj(depth, vec4(at2(i), reference(i), 1.0) * p.x)", EXACT),
    ("vec4", "textureLod(plain, at2(i), level(i))", TEXEL),
    ("ivec4", "textureLod(signs, at2(i), level(i))", EXACT),
    ("uvec4", "textureLod(counts, at2(i), level(i))", EXACT),
    ("vec4", "textureLod(volume, at3(i), level(i))", TEXEL),
    ("vec4", "textureLod(cube, towards(i), level(i))", TEXEL),
    ("vec4", "textureLod(layers, in_layer(i), level(i))", TEXEL),
    ("float", "textureLod(depth, vec3(at2(i), reference(i)), level(i))", EXACT),
    ("vec4", "textureOffset(plain, at2(i), ivec2(3, -2))", TEXEL),
    ("ivec4", "textureOffset(signs, at2(i), ivec2(-8, 7))", EXACT),
    ("vec4", "textureOffset(volume, at3(i), ivec3(1, -3, 2))", TEXEL),
    ("vec4", "textureOffset(layers, in_layer(i), ivec2(-1, 4))", TEXEL),
    ("float", "textureOffset(depth, vec3(at2(i), reference(i)), ivec2(2, 5))", EXACT),
    ("vec4", "texelFetch(plain, ivec2(i.x & 15, i.y & 7), 0)", TEXEL),
    ("vec4", "texelFetch(plain, ivec2(i.x & 3, i.y & 1), 2)", TEXEL),
    ("vec4", "texelFetchOffset(plain, ivec2(i.x & 7, i.y & 3), 0, ivec2(7, 4))", TEXEL),
    ("vec4", "texelFetchOffset(volume, ivec3(i.x & 3, 4 + (i.y & 7), i.z & 1), 0, ivec3(4, -4, 2))", TEXEL),
    ("vec4", "texelFetchOffset(layers, ivec3(i.x & 7, i.y & 3, i.z & 3), 0, ivec2(3, 2))", TEXEL),
    ("vec4", "textureProjOffset(plain, vec3(at2(i), 1.0) * p.x, ivec2(-5, 1))", TEXEL),
    ("vec4", "textureProjOffset(plain, vec4(at2(i), f.x, 1.0) * p.x, ivec2(6, -7))", TEXEL),
    ("vec4", "textureProjOffset(volume, vec4(at3(i), 1.0) * p.x, ivec3(-2, 5, 1))", TEXEL),
    ("float", "textureProjOffset(depth, vec4(at2(i), reference(i), 1.0) * p.x, ivec2(1, 3))", EXACT),
    ("vec4", "textureLodOffset(plain, at2(i), level(i), ivec2(1, -1))", TEXEL),
    ("uvec4", "textureLodOffset(counts, at2(i), level(i), ivec2(2, 1))", EXACT),
    ("vec4", "textureLodOffset(volume, at3(i), level(i), ivec3(1, 2, -1))", TEXEL),
    ("vec4", "textureLodOffset(layers, in_layer(i), level(i), ivec2(-2, 3))", TEXEL),
    ("float", "textureLodOffset(depth, vec3(at2(i), reference(i)), level(i), ivec2(-3, 1))", EXACT),
    ("vec4", "textureProjLod(plain, vec3(at2(i), 1.0) * p.x, level(i))", TEXEL),
    ("vec4", "textureProjLod(plain, vec4(at2(i), f.x, 1.0) * p.x, level(i))", TEXEL),
    ("vec4", "textureProjLod(volume, vec4(at3(i), 1.0) * p.x, level(i))", TEXEL),
    ("float", "textureProjLod(depth, vec4(at2(i), reference(i), 1.0) * p.x, level(i))", EXACT),
    ("vec4", "textureProjLodOffset(plain, vec3(at2(i), 1.0) * p.x, level(i), ivec2(2, -1))", TEXEL),
    ("vec4", "textureProjLodOffset(volume, vec4(at3(i), 1.0) * p.x, level(i), ivec3(3, 1, -2))", TEXEL),
    ("float", "textureProjLodOffset(depth, vec4(at2(i), reference(i), 1.0) * p.x, level(i), ivec2(1))", EXACT),
    ("vec4", "textureGrad(plain, at2(i), vec2(apart(16, i), 0.0), vec2(0.0, 0.01))", TEXEL),
    ("vec4", "textureGrad(plain, at2(i), vec2(0.001, 0.0), vec2(0.0, apart(8, i)))", TEXEL),
    ("ivec4", "textureGrad(signs, at2(i), vec2(apart(16, i), 0.0), vec2(0.0))", EXACT),
    ("vec4", "textureGrad(volume, at3(i), vec3(0.0, apart(16, i), 0.0), vec3(0.0))", TEXEL),
    ("vec4", "textureGrad(volume, at3(i), vec3(0.0), vec3(0.0, 0.0, apart(4, i)))", TEXEL),
    ("vec4", "textureGrad(layers, in_layer(i), vec2(0.0), vec2(0.0, apart(8, i)))", TEXEL),
    ("vec4", "textureGrad(cube, above(i), vec3(2.0 * apart(8, i), 0.0, 0.0), vec3(0.0))", TEXEL),
    ("vec4", "textureGrad(cube, above(i).xzy, vec3(0.0), vec3(0.0, 0.0, 2.0 * apart(8, i)))", TEXEL),
    (
        "float",
        "textureGrad(cube_depth, vec4(above(i), reference(i)), vec3(0.0, 2.0 * apart(8, i), 0.0), vec3(0.0))",
        EXACT,
    ),
    ("float", "textureGrad(depth, vec3(at2(i), reference(i)), vec2(apart(16, i), 0.0), vec2(0.0))", EXACT),
    ("float", "textureGrad(layers_depth, vec4(in_layer(i), reference(i)), vec2(0.0), vec2(0.0, apart(8, i)))", EXACT),
    ("vec4", "textureGradOffset(plain, at2(i), vec2(apart(16, i), 0.0), vec2(0.0), ivec2(-3, 1))", TEXEL),
    ("vec4", "textureGradOffset(volume, at3(i), vec3(apart(8, i), 0.0, 0.0), vec3(0.0), ivec3(1, 2, 3))", TEXEL),
    ("vec4", "textureGradOffset(layers, in_layer(i), vec2(0.0), vec2(0.0, apart(8, i)), ivec2(4, 1))", TEXEL),
    (
        "float",
        "textureGradOffset(depth, vec3(at2(i), reference(i)), vec2(apart(16, i), 0.0), vec2(0.0), ivec2(1, -1))",
        EXACT,
    ),
    ("vec4", "textureProjGrad(plain, vec3(at2(i), 1.0) * p.x, vec2(apart(16, i), 0.0), vec2(0.0))", TEXEL),
    ("vec4", "textureProjGrad(volume, vec4(at3(i), 1.0) * p.x, vec3(0.0), vec3(0.0, apart(16, i), 0.0))", TEXEL),
    (
        "float",
        "textureProjGrad(depth, vec4(at2(i), reference(i), 1.0) * p.x, vec2(0.0), vec2(0.0, apart(8, i)))",
        EXACT,
    ),
    (
        "vec4",
        "textureProjGradOffset(plain, vec4(at2(i), f.x, 1.0) * p.x, vec2(apart(16, i), 0.0), vec2(0.0), ivec2(1, 2))",
        TEXEL,
    ),
    ("ivec2", "textureSize(counts, 1)", EXACT),
    ("ivec2", "textureSize(cube_depth, 0)", EXACT),
];

/// Lookups whose level the pixels beside each other choose, and what else is
/// told from them: in the fragment shader alone.
const DERIVED: &[(&str, &str, Tolerance)] = &[
    ("vec4", "texture(plain, gl_FragCoord.xy / vec2(16.0, 8.0))", TEXEL),
    ("vec4", "texture(plain, gl_FragCoord.xy * 2.0 / vec2(16.0, 8.0))", TEXEL),
    ("vec4", "texture(plain, gl_FragCoord.xy * 4.0 / vec2(16.0, 8.0))", TEXEL),
    ("vec4", "texture(plain, gl_FragCoord.xy / vec2(16.0, 8.0), 1.0)", TEXEL),
    ("vec4", "texture(plain, (gl_FragCoord.xy * 4.0 + 0.5) / vec2(16.0, 8.0), -1.0)", TEXEL),
    ("ivec4", "texture(signs, gl_FragCoord.xy * 2.0 / vec2(16.0, 8.0), 1.0)", EXACT),
    ("vec4", "texture(volume, vec3(gl_FragCoord.xy * 2.0 / vec2(8.0, 16.0), at(4, i.z)))", TEXEL),
    ("vec4", "texture(volume, vec3(gl_FragCoord.xy / vec2(8.0, 16.0), at(4, i.z)), 1.0)", TEXEL),
    ("vec4", "texture(layers, vec3(gl_FragCoord.xy * 2.0 / vec2(16.0, 8.0), i.z & 3))", TEXEL),
    ("vec4", "texture(layers, vec3(gl_FragCoord.xy / vec2(16.0, 8.0), i.z & 3), 2.0)", TEXEL),
    ("float", "texture(depth, vec3(gl_FragCoord.xy * 2.0 / vec2(16.0, 8.0), reference(i)))", EXACT),
    ("float", "texture(depth, vec3(gl_FragCoord.xy / vec2(16.0, 8.0), reference(i)), 1.0)", EXACT),
    ("float", "texture(layers_depth, vec4(gl_FragCoord.xy * 2.0 / vec2(16.0, 8.0), i.z & 3, reference(i)))", EXACT),
    ("vec4", "textureProj(plain, vec3(gl_FragCoord.xy * 2.0 / vec2(16.0, 8.0), 1.0))", TEXEL),
    ("vec4", "textureProj(plain, vec3(gl_FragCoord.xy / vec2(16.0, 8.0), 1.0), 1.0)", TEXEL),
    ("vec4", "textureOffset(plain, gl_FragCoord.xy * 2.0 / vec2(16.0, 8.0), ivec2(1, 2))", TEXEL),
    ("vec4", "textureOffset(plain, gl_FragCoord.xy / vec2(16.0, 8.0), ivec2(3, 1), 1.0)", TEXEL),
    ("vec4", "textureProjOffset(plain, vec3(gl_FragCoord.xy / vec2(16.0, 8.0), 1.0), ivec2(2, 1), 2.0)", TEXEL),
    ("vec2", "dFdx(gl_FragCoord.xy * 3.0)", ROUNDED),
    ("vec2", "dFdy(gl_FragCoord.xy * 3.0)", ROUNDED),
    ("vec2", "fwidth(gl_FragCoord.xy * vec2(-3.0, 2.0))", ROUNDED),
    ("vec4", "gl_FragCoord", ROUNDED),
];

/// What softpipe gets wrong: it reads one level for four vertices, and points
/// have the side of the last triangle there.
const BEYOND_SOFTPIPE: [&[(&str, &str, Tolerance)]; 2] = [
    &[
        ("ivec4", "texelFetch(signs, ivec2(i.x & 15, i.y & 7) >> (i.z & 3), i.z & 3)", EXACT),
        ("uvec4", "texelFetch(counts, ivec2(i.x & 15, i.y & 7) >> (i.z & 3), i.z & 3)", EXACT),
        ("vec4", "texelFetch(volume, ivec3(i.x & 7, i.y & 15, i.z & 3) >> (i.w & 1), i.w & 1)", TEXEL),
        ("vec4", "texelFetch(layers, ivec3(ivec2(i.x & 15, i.y & 7) >> (i.w & 3), i.z & 3), i.w & 3)", TEXEL),
        ("ivec2", "textureSize(plain, i.x & 3)", EXACT),
        ("ivec3", "textureSize(volume, i.x & 1)", EXACT),
        ("ivec2", "textureSize(cube, i.x & 1)", EXACT),
        ("ivec3", "textureSize(layers, i.x & 3)", EXACT),
        ("ivec2", "textureSize(depth, i.x & 3)", EXACT),
        ("ivec3", "textureSize(layers_depth, i.x & 3)", EXACT),
    ],
    &[("bool", "gl_FrontFacing", EXACT)],
];

/// Expressions a program computes, each as four words.
const AT_ONCE: usize = 4;

/// Vertices, or pixels.
const ROWS: usize = 96;

/// What an expression of a type is as four words.
fn as_words(ty: &str, expression: &str) -> String {
    let (scalar, n) = match ty {
        "float" | "int" | "uint" | "bool" => (ty, 1),
        _ => {
            let scalar = match ty.split("vec").next() {
                Some("i") => "int",
                Some("u") => "uint",
                Some("b") => "bool",
                _ => "float",
            };
            (scalar, usize::from(ty.as_bytes()[ty.len() - 1] - b'0'))
        }
    };
    let words = match (scalar, n) {
        ("float", _) => format!("floatBitsToUint({expression})"),
        (_, 1) => format!("uint({expression})"),
        _ => format!("uvec{n}({expression})"),
    };
    format!("uvec4({words}{})", ", 0".repeat(4 - n))
}

/// Random numbers, the same every time.
fn numbers() -> impl FnMut() -> u32 {
    let mut seed = 0x2545_F491u32;
    move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    }
}

/// The numbers of each row: `f`, `n`, `p`, `i` and `u`, by component.
fn rows() -> Vec<[u32; 20]> {
    let mut random = numbers();
    let floats = [0.0f32, 1.0, -1.0, 0.5, -0.5, 1.5, 2.5, -2.5, 3.0, -7.75, 100.0, 1e-3];
    let units = [0.0f32, 1.0, -1.0, 0.5, -0.5, 0.75, -0.999, 0.999, 1e-3, -0.25];
    let positives = [1.0f32, 0.5, 2.0, 0.01, 64.0, 100.0, 1.5, 7.0];
    let ints = [0u32, 1, !0, 2, 7, !6, 0x7FFF_FFFF, 0x8000_0000, 0x5555_5555, 0xFFFF, 31, 100];
    (0..ROWS)
        .map(|row| {
            std::array::from_fn(|k| {
                let r = random();
                // Between 0 and 1.
                let part = (r >> 8) as f32 / 16_777_216.0;
                let pick = (row * 7 + k * 5) % 13 + if row < 48 { 0 } else { 100 };
                let float = |special: &[f32], x: f32| special.get(pick).copied().unwrap_or(x).to_bits();
                match k / 4 {
                    0 => float(&floats, (part - 0.5) * 40.0),
                    1 => float(&units, part * 2.0 - 1.0),
                    2 => float(&positives, 0.01 + part * 20.0),
                    // Some large, some small.
                    _ => ints.get(pick).copied().unwrap_or(r >> (row % 24)),
                }
            })
        })
        .collect()
}

/// The inputs' names and types, in the order of [`rows`].
const INPUTS: [(&str, &str); 5] = [("vec4", "f"), ("vec4", "n"), ("vec4", "p"), ("ivec4", "i"), ("uvec4", "u")];

/// Sets the inputs of program `p` to `rows`.
fn inputs(c: &mut Context, p: u32, rows: &[[u32; 20]]) {
    let b = c.gen_buffer();
    c.bind_buffer(gl::ARRAY_BUFFER, b);
    let bytes: Vec<u8> = rows.as_flattened().iter().flat_map(|w| w.to_le_bytes()).collect();
    c.buffer_data(gl::ARRAY_BUFFER, &bytes, gl::STATIC_DRAW);
    for (k, (ty, name)) in INPUTS.into_iter().enumerate() {
        // One that no expression of the program reads is not there.
        let Ok(at) = u32::try_from(c.get_attrib_location(p, &format!("a_{name}"))) else { continue };
        match ty {
            "vec4" => c.vertex_attrib_pointer(at, 4, gl::FLOAT, false, 80, 16 * k),
            "ivec4" => c.vertex_attrib_i_pointer(at, 4, gl::INT, 80, 16 * k),
            _ => c.vertex_attrib_i_pointer(at, 4, gl::UNSIGNED_INT, 80, 16 * k),
        }
        c.enable_vertex_attrib_array(at);
    }
}

/// Makes the textures of [`SAMPLERS`], each at its unit: 16x8 texels, in four
/// layers where it has any, 8x16x4 of the volume, and faces of 8x8; random
/// ones, on every level, and which level is read is told by the nearest.
fn textures(c: &mut Context) {
    let mut random = numbers();
    const FLAT: [i32; 3] = [16, 8, 1];
    const LAYERS: [i32; 3] = [16, 8, 4];
    const FACES: [i32; 3] = [8, 8, 6];
    let kinds = [
        (gl::TEXTURE_2D, gl::RGBA8, gl::RGBA, gl::UNSIGNED_BYTE, FLAT, gl::REPEAT),
        (gl::TEXTURE_2D, gl::RGBA8I, gl::RGBA_INTEGER, gl::BYTE, FLAT, gl::CLAMP_TO_EDGE),
        (gl::TEXTURE_2D, gl::RGBA32UI, gl::RGBA_INTEGER, gl::UNSIGNED_INT, FLAT, gl::MIRRORED_REPEAT),
        (gl::TEXTURE_3D, gl::RGBA8, gl::RGBA, gl::UNSIGNED_BYTE, [8, 16, 4], gl::MIRRORED_REPEAT),
        (gl::TEXTURE_CUBE_MAP, gl::RGBA8, gl::RGBA, gl::UNSIGNED_BYTE, FACES, gl::REPEAT),
        (gl::TEXTURE_2D_ARRAY, gl::RGBA8, gl::RGBA, gl::UNSIGNED_BYTE, LAYERS, gl::REPEAT),
        (gl::TEXTURE_2D, gl::DEPTH_COMPONENT32F, gl::DEPTH_COMPONENT, gl::FLOAT, FLAT, gl::CLAMP_TO_EDGE),
        (gl::TEXTURE_CUBE_MAP, gl::DEPTH_COMPONENT32F, gl::DEPTH_COMPONENT, gl::FLOAT, FACES, gl::REPEAT),
        (gl::TEXTURE_2D_ARRAY, gl::DEPTH_COMPONENT32F, gl::DEPTH_COMPONENT, gl::FLOAT, LAYERS, gl::REPEAT),
    ];
    for (unit, (target, internal, format, ty, [w, h, d], wrap)) in kinds.into_iter().enumerate() {
        c.active_texture(gl::TEXTURE0 + unit as u32);
        let t = c.gen_texture();
        c.bind_texture(target, t);
        let levels = w.max(h).ilog2() as i32 + 1;
        let deep = matches!(target, gl::TEXTURE_3D | gl::TEXTURE_2D_ARRAY);
        if deep {
            c.tex_storage_3d(target, levels, internal, w, h, d);
        } else {
            c.tex_storage_2d(target, levels, internal, w, h);
        }
        for level in 0..levels {
            let (w, h) = ((w >> level).max(1), (h >> level).max(1));
            let d = if target == gl::TEXTURE_3D { (d >> level).max(1) } else { d };
            let texel_words = if internal == gl::RGBA32UI { 4 } else { 1 };
            let mut texels = |n: i32| -> Vec<u8> {
                (0..n * texel_words)
                    .flat_map(|_| match ty {
                        // Sixteenths, between which the references are.
                        gl::FLOAT => ((random() >> 28) as f32 / 16.0).to_le_bytes(),
                        _ => random().to_le_bytes(),
                    })
                    .collect()
            };
            match target {
                gl::TEXTURE_CUBE_MAP => {
                    for face in 0..6 {
                        let at = gl::TEXTURE_CUBE_MAP_POSITIVE_X + face;
                        c.tex_sub_image_2d(at, level, 0, 0, w, h, format, ty, &texels(w * h)[..]);
                    }
                }
                _ if deep => {
                    c.tex_sub_image_3d(target, level, 0, 0, 0, w, h, d, format, ty, &texels(w * h * d)[..]);
                }
                _ => c.tex_sub_image_2d(target, level, 0, 0, w, h, format, ty, &texels(w * h)[..]),
            }
        }
        for way in [gl::TEXTURE_WRAP_S, gl::TEXTURE_WRAP_T, gl::TEXTURE_WRAP_R] {
            c.tex_parameteri(target, way, wrap as i32);
        }
        c.tex_parameteri(target, gl::TEXTURE_MIN_FILTER, gl::NEAREST_MIPMAP_NEAREST as i32);
        c.tex_parameteri(target, gl::TEXTURE_MAG_FILTER, gl::NEAREST as i32);
        if format == gl::DEPTH_COMPONENT {
            c.tex_parameteri(target, gl::TEXTURE_COMPARE_MODE, gl::COMPARE_REF_TO_TEXTURE as i32);
            c.tex_parameteri(target, gl::TEXTURE_COMPARE_FUNC, gl::LESS as i32);
        }
        no_error(c);
    }
}

/// Gives the samplers of [`SAMPLERS`] that program `p`, in use, has their
/// units.
fn units(c: &mut Context, p: u32) {
    let names = SAMPLERS.lines().filter_map(|l| l.strip_prefix("uniform ")?.strip_suffix(';')?.rsplit(' ').next());
    for (unit, name) in names.enumerate() {
        let at = c.get_uniform_location(p, name);
        if at >= 0 {
            c.uniform1i(at, unit as i32);
        }
    }
}

fn words(bytes: &[u8]) -> Vec<u32> {
    bytes.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect()
}

/// What the vertex shader computes of `expressions`, with what `shared`
/// declares: four words of each, one expression after the other, for every
/// row.
fn in_vertices(c: &mut Context, shared: &str, expressions: &[String], rows: &[[u32; 20]]) -> Vec<Vec<u32>> {
    let declared: String = INPUTS.iter().map(|(ty, name)| format!("in {ty} a_{name};\n")).collect();
    let locals: String = INPUTS.iter().map(|(ty, name)| format!("{ty} {name} = a_{name};\n")).collect();
    let outs: String = (0..expressions.len()).map(|k| format!("flat out uvec4 r{k};\n")).collect();
    let sums: String = expressions.iter().enumerate().map(|(k, e)| format!("r{k} = {e};\n")).collect();
    let vs = format!(
        "#version 300 es
        precision highp float; precision highp int;
        {declared}{outs}{shared}
        void main() {{ {locals}{sums} gl_Position = vec4(0.0, 0.0, 0.0, 1.0); gl_PointSize = 1.0; }}"
    );
    let fs = "#version 300 es\nprecision mediump float; out vec4 o; void main() { o = vec4(1.0); }";
    let names: Vec<String> = (0..expressions.len()).map(|k| format!("r{k}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let p = c.create_program();
    for (kind, source) in [(gl::VERTEX_SHADER, vs.as_str()), (gl::FRAGMENT_SHADER, fs)] {
        let s = c.create_shader(kind);
        c.shader_source(s, &[source]);
        c.compile_shader(s);
        assert_eq!(c.get_shaderiv(s, gl::COMPILE_STATUS), 1, "{}\n{source}", c.get_shader_info_log(s));
        c.attach_shader(p, s);
    }
    c.transform_feedback_varyings(p, &names, gl::INTERLEAVED_ATTRIBS);
    c.link_program(p);
    assert_eq!(c.get_programiv(p, gl::LINK_STATUS), 1, "{}", c.get_program_info_log(p));
    c.use_program(p);
    units(c, p);
    inputs(c, p, rows);
    let size = 16 * expressions.len() * rows.len();
    let captured = c.gen_buffer();
    c.bind_buffer_base(gl::TRANSFORM_FEEDBACK_BUFFER, 0, captured);
    c.buffer_data_size(gl::TRANSFORM_FEEDBACK_BUFFER, size, gl::STREAM_READ);
    c.enable(gl::RASTERIZER_DISCARD);
    c.begin_transform_feedback(gl::POINTS);
    c.draw_arrays(gl::POINTS, 0, rows.len() as i32);
    c.end_transform_feedback();
    c.disable(gl::RASTERIZER_DISCARD);
    no_error(c);
    let bytes = c.map_buffer_range(gl::TRANSFORM_FEEDBACK_BUFFER, 0, size, gl::MAP_READ_BIT).unwrap().to_vec();
    c.unmap_buffer(gl::TRANSFORM_FEEDBACK_BUFFER);
    words(&bytes).chunks(4 * expressions.len()).map(<[u32]>::to_vec).collect()
}

/// What the fragment shader computes of `expressions`, as [`in_vertices`].
fn in_pixels(c: &mut Context, shared: &str, expressions: &[String], rows: &[[u32; 20]]) -> Vec<Vec<u32>> {
    let declared: String =
        INPUTS.iter().map(|(ty, name)| format!("in {ty} a_{name}; flat out {ty} {name};\n")).collect();
    let passed: String = INPUTS.iter().map(|(_, name)| format!("{name} = a_{name};\n")).collect();
    let vs = format!(
        "#version 300 es
        {declared}
        void main() {{
            {passed}
            gl_Position = vec4((float(gl_VertexID) + 0.5) * {}.0 / {ROWS}.0 - 1.0, 0.0, 0.0, 1.0);
            gl_PointSize = 1.0;
        }}",
        2
    );
    let ins: String = INPUTS.iter().map(|(ty, name)| format!("flat in {ty} {name};\n")).collect();
    let outs: String = (0..expressions.len()).map(|k| format!("layout(location = {k}) out uvec4 r{k};\n")).collect();
    let sums: String = expressions.iter().enumerate().map(|(k, e)| format!("r{k} = {e};\n")).collect();
    let fs = format!(
        "#version 300 es
        precision highp float; precision highp int;
        {ins}{outs}{shared}
        void main() {{ {sums} }}"
    );
    let p = program(c, &vs, &fs);
    c.use_program(p);
    units(c, p);
    inputs(c, p, rows);
    let f = c.gen_framebuffer();
    c.bind_framebuffer(gl::FRAMEBUFFER, f);
    let buffers: Vec<u32> = (0..expressions.len() as u32).map(|k| gl::COLOR_ATTACHMENT0 + k).collect();
    for &at in &buffers {
        let rb = c.gen_renderbuffer();
        c.bind_renderbuffer(gl::RENDERBUFFER, rb);
        c.renderbuffer_storage(gl::RENDERBUFFER, gl::RGBA32UI, rows.len() as i32, 1);
        c.framebuffer_renderbuffer(gl::FRAMEBUFFER, at, gl::RENDERBUFFER, rb);
    }
    c.draw_buffers(&buffers);
    c.viewport(0, 0, rows.len() as i32, 1);
    c.draw_arrays(gl::POINTS, 0, rows.len() as i32);
    let mut out = vec![vec![0u32; 4 * expressions.len()]; rows.len()];
    for (k, &at) in buffers.iter().enumerate() {
        let mut bytes = vec![0u8; 16 * rows.len()];
        c.read_buffer(at);
        c.read_pixels(0, 0, rows.len() as i32, 1, gl::RGBA_INTEGER, gl::UNSIGNED_INT, &mut bytes[..]);
        for (row, got) in out.iter_mut().zip(words(&bytes).as_chunks::<4>().0) {
            row[4 * k..4 * k + 4].copy_from_slice(got);
        }
    }
    no_error(c);
    c.bind_framebuffer(gl::FRAMEBUFFER, 0);
    out
}

/// Whether a result is within `tolerance` of the interpreter's.
fn agrees(float: bool, got: u32, want: u32, tolerance: Tolerance) -> bool {
    if got == want {
        return true;
    }
    if !float {
        return false;
    }
    let (got, want) = (f64::from(f32::from_bits(got)), f64::from(f32::from_bits(want)));
    (got.is_nan() && want.is_nan()) || got == want || (got - want).abs() <= tolerance * want.abs().max(1.0)
}

/// Computes `lists` of expressions, with what `shared` declares, on the GPU
/// and by the interpreter, and says where they differ; none of the second
/// list in the vertex shader.
fn compare(shared: &str, lists: [&[(&str, &str, Tolerance)]; 2], prepare: fn(&mut Context)) {
    if !virgl_requested() {
        println!("skipped: there is no GPU to compare");
        return;
    }
    let mut gpu = context(1, 1);
    let mut soft = Context::new(Box::new(SoftBackend::new(Box::new(StdWorkers(1)))), Config::default());
    prepare(&mut gpu);
    prepare(&mut soft);
    let rows = rows();
    let mut wrong = Vec::new();
    let [both, pixels] = lists;
    let groups = both.chunks(AT_ONCE).map(|g| (g, true)).chain(pixels.chunks(AT_ONCE).map(|g| (g, false)));
    for (group, vertices) in groups {
        let expressions: Vec<String> = group.iter().map(|(ty, e, _)| as_words(ty, e)).collect();
        let stages = [("vertex", in_vertices as fn(&mut _, &_, &_, &_) -> _), ("fragment", in_pixels)];
        for (stage, run) in &stages[usize::from(!vertices)..] {
            let got: Vec<Vec<u32>> = run(&mut gpu, shared, &expressions, &rows);
            let want: Vec<Vec<u32>> = run(&mut soft, shared, &expressions, &rows);
            for (k, (ty, expression, tolerance)) in group.iter().enumerate() {
                let float = matches!(*ty, "float" | "vec2" | "vec3" | "vec4");
                let differ = (0..rows.len()).find_map(|r| {
                    let (got, want) = (&got[r][4 * k..4 * k + 4], &want[r][4 * k..4 * k + 4]);
                    let ok = got.iter().zip(want).all(|(g, w)| agrees(float, *g, *w, *tolerance));
                    (!ok).then(|| (r, got.to_vec(), want.to_vec()))
                });
                if let Some((r, got, want)) = differ {
                    let show = |w: &[u32]| {
                        if float {
                            format!("{:?}", w.iter().map(|w| f32::from_bits(*w)).collect::<Vec<_>>())
                        } else {
                            format!("{w:x?}")
                        }
                    };
                    let (f, i) = rows[r].split_at(12);
                    let f: Vec<f32> = f.iter().map(|w| f32::from_bits(*w)).collect();
                    wrong.push(format!(
                        "{expression} in the {stage} shader, row {r}: {}, not {}, of f, n, p {f:?} and i, u {i:x?}",
                        show(&got),
                        show(&want)
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn gpus_compute_what_the_interpreter_does() {
    if on_virgl() {
        println!("skipped: the driver is the host's, and not Veda's to test");
        return;
    }
    compare(FUNCTIONS, [EXPRESSIONS, &[]], |_| ());
}

#[test]
fn gpus_look_up_what_the_interpreter_does() {
    compare(SAMPLERS, [LOOKUPS, DERIVED], textures);
    if !on_softpipe() {
        compare(SAMPLERS, BEYOND_SOFTPIPE, textures);
    }
}
