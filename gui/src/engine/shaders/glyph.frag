#version 330 core

uniform sampler2D u_atlas;
uniform float u_is_color;
in vec2 v_uv;
in vec4 v_color;
out vec4 fragColor;

void main() {
    if (u_is_color > 0.5) {
        vec4 c = texture(u_atlas, v_uv);
        fragColor = vec4(c.rgb * v_color.rgb * v_color.a, c.a * v_color.a);
    } else {
        float cov = texture(u_atlas, v_uv).r;
        // Perceptual stem-darkening coverage gamma:
        // Keeps thin dark ink crisp on luminous glass and white ink anti-halation sharp.
        float lum = dot(v_color.rgb, vec3(0.2126, 0.7152, 0.0722));
        float darkInk = 1.0 - smoothstep(0.25, 0.75, lum);
        float gamma = mix(0.86, 0.72, darkInk);
        cov = pow(clamp(cov, 0.0, 1.0), gamma);
        float alpha = cov * v_color.a;
        fragColor = vec4(v_color.rgb * alpha, alpha);
    }
}
