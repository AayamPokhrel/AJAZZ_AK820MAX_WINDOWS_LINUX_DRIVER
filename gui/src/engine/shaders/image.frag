#version 330 core

uniform sampler2D u_tex;
in vec2 v_uv;
in vec4 v_color;
out vec4 fragColor;

void main() {
    vec4 px = texture(u_tex, v_uv);
    // Input PNG textures are straight alpha; output premultiplied RGBA
    float a = px.a * v_color.a;
    fragColor = vec4(px.rgb * v_color.rgb * a, a);
}
