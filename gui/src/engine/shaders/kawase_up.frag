#version 330 core

uniform sampler2D u_tex;
uniform vec2 u_texel_size; // 1.0 / src_size_px
uniform vec2 u_dst_size;   // dst_size_px
out vec4 fragColor;

void main() {
    vec2 uv = gl_FragCoord.xy / max(u_dst_size, vec2(1.0));
    vec2 minUv = u_texel_size * 0.5;
    vec2 maxUv = vec2(1.0) - minUv;
    vec2 hp = u_texel_size * 1.25;

    vec4 sum = vec4(0.0);
    sum += texture(u_tex, clamp(uv + vec2(-hp.x * 2.0, 0.0), minUv, maxUv));
    sum += texture(u_tex, clamp(uv + vec2( hp.x * 2.0, 0.0), minUv, maxUv));
    sum += texture(u_tex, clamp(uv + vec2(0.0, -hp.y * 2.0), minUv, maxUv));
    sum += texture(u_tex, clamp(uv + vec2(0.0,  hp.y * 2.0), minUv, maxUv));

    sum += texture(u_tex, clamp(uv + vec2(-hp.x, -hp.y), minUv, maxUv)) * 2.0;
    sum += texture(u_tex, clamp(uv + vec2( hp.x, -hp.y), minUv, maxUv)) * 2.0;
    sum += texture(u_tex, clamp(uv + vec2(-hp.x,  hp.y), minUv, maxUv)) * 2.0;
    sum += texture(u_tex, clamp(uv + vec2( hp.x,  hp.y), minUv, maxUv)) * 2.0;
    fragColor = sum / 12.0;
}
