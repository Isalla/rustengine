#version 460
#extension GL_EXT_ray_query : require

// Einsammel-Pass (Phase 1): eine gebündelte Ladung Sondenstrahlen durch
// den TLAS — Treffer-Enfernung, Primitive und Flächenlage in den
// Ausgabepuffer. Die Richtung liegt bereits normiert im Puffer (die
// CPU-Seite normiert; `inversesqrt`-Näherung wäre auf Vendor-Hardware
// nicht paritätstauglich).

layout(local_size_x = 64, local_size_y = 1, local_size_z = 1) in;

layout(set = 0, binding = 0) uniform accelerationStructureEXT tlas;
layout(set = 0, binding = 1) buffer PB { vec4 data[]; } pb;
layout(set = 0, binding = 2) uniform UC { uint n_probes; float tmin; float tmax; float pad0; } uc;
layout(set = 0, binding = 3) buffer TB { vec4 data[]; } tb; // je Dreieck: a,b,c,emis (im Cast ungenutzt)
layout(set = 0, binding = 4) buffer HB { vec4 r[]; } hb;

void main() {
    uint i = gl_GlobalInvocationID.x;
    if (i >= uc.n_probes) {
        return;
    }
    vec3 ro = pb.data[i].xyz;
    vec3 rd = pb.data[uc.n_probes + i].xyz;
    rayQueryEXT rq;
    rayQueryInitializeEXT(rq, tlas, gl_RayFlagsNoneEXT, 0xFF, ro, uc.tmin, rd, uc.tmax);
    // Ray-Query-Semantik: Dreiecks-Treffer sind Kandidaten und müssen
    // committet werden; wer bestätigt, bekommt den nächstgelegenen Treffer.
    while (rayQueryProceedEXT(rq)) {
        if (rayQueryGetIntersectionTypeEXT(rq, false) == gl_RayQueryCandidateIntersectionTriangleEXT) {
            rayQueryConfirmIntersectionEXT(rq);
        }
    }
    if (rayQueryGetIntersectionTypeEXT(rq, true) == 1u) {
        float t = rayQueryGetIntersectionTEXT(rq, true);
        uint prim = rayQueryGetIntersectionPrimitiveIndexEXT(rq, true);
        bool front = rayQueryGetIntersectionFrontFaceEXT(rq, true);
        hb.r[2u * i] = vec4(t, float(prim), front ? 1.0 : -1.0, 1.0);
        hb.r[2u * i + 1u] = vec4(ro + rd * t, 0.0);
    } else {
        hb.r[2u * i] = vec4(-1.0, 0.0, 0.0, 0.0);
        hb.r[2u * i + 1u] = vec4(0.0, 0.0, 0.0, 0.0);
    }
}
