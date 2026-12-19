#version 440
// Rounded-corner image in one pass: samples the Image's own texture (no
// offscreen layer, no mask texture) and fades the corners with a
// rounded-rect distance field. Compile with packaging/compile-shaders.sh.
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec2 size;    // item size, logical px
    float radius; // corner radius, logical px
    vec4 crop;    // texture window: x, y, width, height (0..1)
};
layout(binding = 1) uniform sampler2D source;

void main() {
    vec2 p = (qt_TexCoord0 - 0.5) * size;
    vec2 q = abs(p) - (size * 0.5 - vec2(radius));
    float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - radius;
    float aa = max(fwidth(d), 1e-4);
    float a = 1.0 - smoothstep(-0.5 * aa, 0.5 * aa, d);
    fragColor = texture(source, crop.xy + qt_TexCoord0 * crop.zw) * (a * qt_Opacity);
}
