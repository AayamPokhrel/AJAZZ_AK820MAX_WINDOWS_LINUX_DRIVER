#version 330 core

uniform sampler2D u_scene;  // premultiplied client pixels, before the lens
uniform sampler2D u_kawase; // only used for the larger frosted panels
uniform vec2 u_fb_px;
uniform vec4 u_bounds;      // center in physical pixels, half-size in points
uniform vec4 u_shape;       // radius, display scale, corner exponent
uniform vec4 u_pointer;     // pointer relative to center, merge radius, has neighbor
uniform vec4 u_neighbor;
uniform vec4 u_optics;      // bevel, thickness, refractive index, dark mode
uniform vec4 u_surface;     // interaction, frosted, control, thumb

out vec4 fragColor;

// Rounded box with an analytic normal. A power greater than two softens
// transitions between the straight sides and the corners of a large sheet.
float boundary(vec2 p, vec2 halfSize, float radius, float power, out vec2 normal) {
    vec2 q = abs(p) - halfSize + radius;
    vec2 corner = max(q, 0.0);
    vec2 side = mix(vec2(-1), vec2(1), step(vec2(0), p));
    float dist;
    if (min(q.x,q.y) <= 0.0) {
        normal = side * (q.x > q.y ? vec2(1,0) : vec2(0,1));
        dist = max(q.x, q.y);
    } else if (power <= 2.0) {
        normal = side * normalize(corner);
        dist = length(corner);
    } else {
        vec2 grad = pow(corner, vec2(power - 1.0));
        normal = side * normalize(grad);
        dist = pow(dot(grad, corner), 1.0 / power);
    }
    return dist - radius;
}

vec4 sampleScene(vec2 pos, float frost) {
    vec2 uv = clamp(pos, vec2(0.5), u_fb_px - 0.5) / u_fb_px;
    vec4 src = texture(u_scene, uv);
    if (frost > 0.0) src = mix(src, texture(u_kawase, uv), frost);
    return src;
}

// Trace a ray through the local air/glass interface to the plane beneath.
// Snell's law bends the ray toward the center as the surface tips at the rim.
vec2 transmit(vec3 normal, float index, float thickness) {
    vec3 ray = refract(vec3(0,0,-1), normal, 1.0 / index);
    return thickness * ray.xy / -ray.z;
}

void main() {
    float scale = max(u_shape.y, 0.5);
    vec2 p = (gl_FragCoord.xy - u_bounds.xy) / scale;
    vec2 h = max(u_bounds.zw, vec2(0.5));
    float radius = clamp(u_shape.x, 0.0, min(h.x,h.y));
    vec2 outward;
    float d = boundary(p, h, radius, u_shape.z, outward);
    if (u_pointer.w > 0.5) {
        vec2 n;
        float other = boundary(p - u_neighbor.xy, u_neighbor.zw,
                               min(u_neighbor.z, u_neighbor.w), 2.0, n);
        float k = max(u_pointer.z, 0.01);
        float t = clamp(0.5 + 0.5 * (other-d)/k, 0.0, 1.0);
        d = mix(other,d,t) - k*t*(1.0-t);
        outward = normalize(mix(n, outward, t) + 1e-6);
    }

    float control = u_surface.z;
    float dark = u_optics.w;
    float activity = u_surface.x;
    float thumb = u_surface.w;
    float aa = 0.68 / scale;
    vec4 under = texelFetch(u_scene, ivec2(gl_FragCoord.xy), 0);
    if (d > -aa) {
        // Thin contact shadow. No secondary black slab inside the control.
        float width = mix(3.8, 1.8, control);
        float shade = mix(0.10, 0.19, dark) * (0.78 - 0.49 * outward.y);
        shade *= exp(-max(d,0.0) / width) * (1.0 - smoothstep(width, 2.1*width, d));
        under = mix(under, vec4(0,0,0,1), shade);
        if (d > aa) {
            fragColor = under;
            return;
        }
    }

    float depth = max(0.0,-d);
    float slope = 0.97 * (1.0 - smoothstep(0.0, max(0.01, u_optics.x), depth));
    vec3 normal = vec3(outward * slope, sqrt(1.0 - slope*slope));
    float thickness = u_optics.y * scale;
    float ior = u_optics.z;
    // The middle of each lens has a low optical power. Keep flat, wide
    // regions quiet and keep sampling bounded inside this control.
    vec2 magnify = p * (0.028 + 0.048*thumb + 0.015*activity) * control;
    vec2 center = gl_FragCoord.xy - magnify * scale;
    float frost = u_surface.y * (0.94 - 0.40*slope);
    vec2 bend = transmit(normal, ior, thickness);
    vec4 light = sampleScene(center + bend, frost);
    if (slope > 0.01) {
        // Short wavelengths bend a little more. Reconstruct a single
        // premultiplied pixel even at a transparent/opaque boundary.
        vec4 red = sampleScene(center + transmit(normal, ior-0.012, thickness), frost);
        vec4 blue = sampleScene(center + transmit(normal, ior+0.017, thickness), frost);
        light.rgb = min(vec3(red.r, light.g, blue.b), vec3(light.a));
    }

    // A clear lens has no base paint. In the flat region, even a fully
    // transparent client pixel stays transparent for the host compositor.
    vec4 glass = light;

    // Fresnel reflection on the actual curved boundary. Sampled LEDs
    // contribute their own color. The pointer moves the reflection locally.
    vec2 delta = u_pointer.xy - p;
    float nearby = 1.0 - smoothstep(0.0, 106.0, length(delta));
    vec2 incoming = normalize(vec2(-0.56,0.96) + nearby*delta/68.0);
    float facing = dot(outward, incoming);
    float key = pow(max(facing,0.0),3.0);
    float bounce = pow(max(-facing,0.0),4.0);
    float grazing = pow(1.0 - normal.z, 3.0);
    float edge = 1.0 - smoothstep(0.28,1.12,depth);
    float reflection = (edge + 0.40*grazing)
        * (0.10 + 0.31*key + 0.19*bounce + 0.14*nearby + 0.08*activity);
    reflection *= mix(0.65,1.0,control);
    float inner = exp(-pow(abs(depth-1.45)/0.68,2.0));
    float shade = (inner * (0.035+0.05*key) + edge*0.13) * (1.0-0.74*dark);
    glass = mix(glass, vec4(0,0,0,1), shade);
    vec3 reflected = vec3(1.0) - 0.43 * max(vec3(0), vec3(light.a)-light.rgb);
    glass = mix(glass, vec4(reflected,1.0), clamp(reflection,0.0,0.68));
    fragColor = mix(under, glass, 1.0 - smoothstep(-aa,aa,d));
}
