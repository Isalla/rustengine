#version 460
#extension GL_EXT_ray_query : require

// Spike-Bild (Phase 0): Primärstrahl aus der Kamera, ein Reflexionsstrahl
// an dunklen (Spiegel-)Flächen, Ergebnis als RGBA-Bild in einen
// Host-Puffer. Die Richtung entsteht hier im Shader — für das Bild ist
// die `inversesqrt`-Näherung ehrlich genug; die Parity läuft über
// `rt_cast` mit CPU-normierten Richtungen.

layout(local_size_x = 16, local_size_y = 16, local_size_z = 1) in;

layout(set = 0, binding = 0) uniform accelerationStructureEXT tlas;
layout(set = 0, binding = 3) buffer TB { vec4 data[]; } tb; // je Dreieck: a,b,c,emis
layout(set = 0, binding = 5) uniform UR {
    vec3 eye;    float width;
    vec3 fwd;    float height;
    vec3 right;  float tan_h;
    vec3 up;     float aspect;
    float mirror; float pad0; float pad1; float pad2;
} ur;
layout(set = 0, binding = 6) buffer IB { vec4 img[]; } ib;

struct Hit {
    bool hit;
    vec3 point;
    vec3 nrm;
    vec3 emis;
};

Hit trace(vec3 ro, vec3 rd, float tmin) {
    Hit h;
    h.hit = false;
    h.point = ro;
    h.nrm = vec3(0.0, 1.0, 0.0);
    h.emis = vec3(0.0);
    rayQueryEXT rq;
    rayQueryInitializeEXT(rq, tlas, gl_RayFlagsTerminateOnFirstHitEXT, 0xFF, ro, tmin, rd, 10000.0);
    // Kandidaten committen (siehe rt_cast): TOFH liefert den ersten — und
    // bei Ray Queries damit auch den nächsten — Dreieckstreffer.
    while (rayQueryProceedEXT(rq)) {
        if (rayQueryGetIntersectionTypeEXT(rq, false) == gl_RayQueryCandidateIntersectionTriangleEXT) {
            rayQueryConfirmIntersectionEXT(rq);
        }
    }
    if (rayQueryGetIntersectionTypeEXT(rq, true) == 1u) {
        float t = rayQueryGetIntersectionTEXT(rq, true);
        uint prim = rayQueryGetIntersectionPrimitiveIndexEXT(rq, true);
        bool front = rayQueryGetIntersectionFrontFaceEXT(rq, true);
        vec3 va = tb.data[4u * prim].xyz;
        vec3 ba = tb.data[4u * prim + 1u].xyz - va;
        vec3 ca = tb.data[4u * prim + 2u].xyz - va;
        vec3 n = normalize(cross(ba, ca));
        h.hit = true;
        h.point = ro + rd * t;
        h.nrm = front ? n : -n;
        h.emis = tb.data[4u * prim + 3u].rgb;
    }
    return h;
}

vec3 sky(float fy) {
    return vec3(0.030, 0.045, 0.070) + vec3(0.045, 0.060, 0.095) * max(1.0 - abs(fy), 0.0);
}

void main() {
    uint px = gl_GlobalInvocationID.x;
    uint py = gl_GlobalInvocationID.y;
    // Randabsicherung: Dispatch-Achsen können über das Bild hinausragen.
    if (px >= uint(ur.width) || py >= uint(ur.height)) {
        return;
    }
    // NDC: Zeile 0 ist Bild oben.
    float fx = (float(px) + 0.5) / ur.width * 2.0 - 1.0;
    float fy = 1.0 - (float(py) + 0.5) / ur.height * 2.0;
    vec3 rd = normalize(ur.fwd + ur.right * (fx * ur.tan_h * ur.aspect) + ur.up * (fy * ur.tan_h));
    Hit h = trace(ur.eye, rd, 0.001);
    vec3 col;
    if (!h.hit) {
        col = sky(fy);
    } else if (h.emis.r + h.emis.g + h.emis.b < 0.05) {
        // dunkle Fläche = Spiegel: ein Reflexionsstrahl
        vec3 rd2 = normalize(reflect(rd, h.nrm));
        Hit h2 = trace(h.point + rd2 * 0.001, rd2, 0.001);
        col = h2.hit ? h2.emis * ur.mirror : sky(fy) * 0.6;
    } else {
        col = h.emis;
    }
    uint gw = gl_NumWorkGroups.x * gl_WorkGroupSize.x;
    ib.img[py * gw + px] = vec4(col, 1.0);
}
