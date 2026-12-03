// A part as the game draws its item picture: metalness workflow, the normal map's R = occlusion and B = reflectance,
// lit only by the picture map's light probe (irradiance cube for diffuse, reflection cube at mip (1 - gloss) * 7
// along the dominant direction with Lazarov's environment BRDF for specular), the game's tone curve, then sRGB.

struct Globals { focal: f32, gain: f32, glow: f32, _pad: f32 }
struct Material { kind: u32, has_nrm: u32, has_spec: u32, _pad: u32 }

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var irr: texture_cube<f32>;
@group(0) @binding(2) var refl: texture_cube<f32>;
@group(0) @binding(3) var smp: sampler;
@group(1) @binding(0) var<uniform> m: Material;
@group(1) @binding(1) var alb_t: texture_2d<f32>;
@group(1) @binding(2) var nrm_t: texture_2d<f32>;
@group(1) @binding(3) var spec_t: texture_2d<f32>;

struct V { @builtin(position) clip: vec4f, @location(0) pos: vec3f, @location(1) nrm: vec3f, @location(2) uv: vec2f }

const NEAR: f32 = 0.1;
const FAR: f32 = 500.0;

// positions come in view space (right-handed, looking down -Z); depth 0..1
@vertex fn vs(@location(0) pos: vec3f, @location(1) nrm: vec3f, @location(2) uv: vec2f) -> V {
    let clip = vec4f(g.focal * pos.x, g.focal * pos.y, (pos.z * FAR + NEAR * FAR) / (NEAR - FAR), -pos.z);
    return V(clip, pos, nrm, uv);
}

fn game(d: vec3f) -> vec3f { return vec3f(d.x, d.y, -d.z); }   // view space -> the game's axes (cube lookups)

fn lazarov(gl: f32, nv: f32, f0: vec3f) -> vec3f {
    let t = vec4f(1.0 / 0.96, 0.475, (0.0275 - 0.25 * 0.04) / 0.96, 0.25) * gl + vec4f(0.0, 0.0, (0.015 - 0.75 * 0.04) / 0.96, 0.75);
    let a0 = t.x * min(t.y, exp2(-9.28 * nv)) + t.z;
    return clamp(a0 + f0 * (t.w - a0), vec3f(0.0), vec3f(1.0));
}

fn finish(c: vec3f) -> vec3f {   // the game's tone curve (toe 0.1), then sRGB
    let x0 = max(c, vec3f(0.0));
    let x = x0 * (12.0 * x0 + 0.1) / (x0 * (12.0 * x0 + 5.0) + 0.05);
    return select(1.055 * pow(x, vec3f(1.0 / 2.4)) - 0.055, 12.92 * x, x < vec3f(0.0031308));
}

@fragment fn fs(v: V) -> @location(0) vec4f {
    // every implicit-derivative sample and derivative first, while control flow is uniform
    let a = textureSample(alb_t, smp, v.uv);
    let b = textureSample(nrm_t, smp, v.uv);
    let s = textureSample(spec_t, smp, v.uv);
    let dp1 = dpdx(v.pos);
    let dp2 = -dpdy(v.pos);   // y up the screen, as in the GL version this was fitted with
    let du1 = dpdx(v.uv);
    let du2 = -dpdy(v.uv);
    if m.kind == 0u && a.a < 0.5 { discard; }
    let alb = a.rgb;   // sampled from an sRGB view: already linear
    if m.kind == 1u { return vec4f(finish(alb * g.glow), 1.0); }   // glow pieces, added
    let vdir = normalize(-v.pos);
    var n = normalize(cross(dp1, dp2));
    if dot(v.nrm, v.nrm) > 0.01 { n = normalize(v.nrm); }
    if dot(n, vdir) < 0.0 { n = -n; }
    var occl = 1.0;
    var reflectance = 1.0;
    if m.has_nrm == 1u {
        var t = vec2f(b.a, b.g) * 2.0 - 1.0;   // xy = .wy, occlusion = .x, reflectance = .z
        t.y = -t.y;   // green points the other way; matches the game's pictures better than as stored
        // the tangent frame from screen derivatives
        let dp2perp = cross(dp2, n);
        let dp1perp = cross(n, dp1);
        let tg = dp2perp * du1.x + dp1perp * du2.x;
        let bt = dp2perp * du1.y + dp1perp * du2.y;
        let inv = inverseSqrt(max(max(dot(tg, tg), dot(bt, bt)), 1e-20));
        n = normalize(mat3x3f(tg * inv, bt * inv, n) * vec3f(t, sqrt(clamp(1.0 - dot(t, t), 0.0, 1.0))));
        occl = b.r;
        reflectance = b.b;
    }
    var gloss = 0.3;
    var metal = 0.0;
    if m.has_spec == 1u { gloss = s.g; metal = s.b; }
    let f0 = mix(vec3f(0.04 * reflectance), alb, metal);
    let dif = alb * (1.0 - 0.04) * (1.0 - metal);
    let nv = clamp(dot(n, vdir), 0.0, 1.0);
    let r = reflect(-vdir, n);
    let sd = mix(n, r, gloss * (sqrt(gloss) + 1.0 - gloss));   // the specular dominant direction
    let col = textureSampleLevel(irr, smp, game(n), 0.0).rgb * dif * clamp(1.0 - dot(f0, vec3f(0.33)), 0.0, 1.0)
            + lazarov(gloss, nv, f0) * textureSampleLevel(refl, smp, game(sd), (1.0 - gloss) * 7.0).rgb;
    return vec4f(finish(g.gain * occl * col), select(1.0, 0.35, m.kind == 2u));
}
