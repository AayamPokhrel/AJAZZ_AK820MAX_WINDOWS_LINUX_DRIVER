#version 330 core

in vec4 v_color;
uniform float u_already_premultiplied;
out vec4 fragColor;

void main() {
    // Support both straight-alpha UI meshes and premultiplied additive Particle/Party meshes
    fragColor = mix(vec4(v_color.rgb * v_color.a, v_color.a), v_color, u_already_premultiplied);
}
