#version 330 core

layout(location = 0) in vec2 a_pos;
layout(location = 1) in vec4 a_color;

uniform vec2 u_viewport_px;
out vec4 v_color;

void main() {
    vec2 ndc = (a_pos / max(u_viewport_px, vec2(1.0))) * 2.0 - 1.0;
    gl_Position = vec4(ndc.x, -ndc.y, 0.0, 1.0);
    v_color = a_color;
}
