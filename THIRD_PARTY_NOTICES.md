# Third-party notices

Code and assets that are not original to this repository, with the
license obligations they carry. Ordinary crate dependencies are covered
by `Cargo.lock` and shipped license texts upstream; this file lists
things that live inside the source tree.

## ASTC decoder (`crates/re-io/src/astc.rs`)

Original Rust implementation written against the Khronos Data Format
Specification annex "Adaptive Scalable Texture Compression". No code was
copied; the derived tables (block-mode row table, ISE range/level
tables, trit and quint decode tables) were materialized from the
specification's algorithms and verified table-by-table against the
reference decoders. The per-block output was fuzz-validated (4000
blocks × 14 2D block sizes × LDR/HDR paths) bit-exact against Binomial's
`basisu_astc_helpers` decoder (Basis Universal, Apache-2.0, itself
fuzz-tested against ARM astcenc), with the Android dEQP `astc_dec`
decoder (Apache-2.0) as a secondary check; divergences against the
latter are confined to its documented rejection-scope quirks. Neither
reference's code is included.

## BC7 decoder (`crates/re-io/src/bc7.rs`)

Bit-layout and decode logic follow the reference implementation
[bcdec](https://github.com/iOrange/bcdec) by Sergii Kudlai, ported to
Rust. The 2- and 3-subset partition tables are taken from bcdec, which
derives them from the Microsoft BC7 specification.

bcdec is dual-licensed MIT / Unlicense; the MIT license text is included
below (choosing the MIT alternative for this port).

> MIT License
>
> Copyright (c) 2022 Sergii Kudlai
>
> Permission is hereby granted, free of charge, to any person obtaining
> a copy of this software and associated documentation files (the
> "Software"), to deal in the Software without restriction, including
> without limitation the rights to use, copy, modify, merge, publish,
> distribute, sublicense, and/or sell copies of the Software, and to
> permit persons to whom the Software is furnished to do so, subject to
> the following conditions:
>
> The above copyright notice and this permission notice shall be
> included in all copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
> EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
> MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
> IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
> CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
> TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
> SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

## ETC2/EAC decoder (`crates/re-io/src/etc2.rs`)

Original Rust implementation written against the OpenGL ES 3.x
specification (Appendix C: block layouts, modes, modifier tables). No
code was copied; the packed bit layouts (including the redundancy
copies of the T, H and planar modes) and the mode discriminator were
cross-validated against three independent open-source decoders:
AssetStudio (`etc.cpp`, MIT), ANGLE (`loadimage_etc.cpp`,
BSD-3-Clause) and SwiftShader (`etcdec.cxx`, Apache-2.0).

## ETC1S transcoder (`crates/re-io/src/etc1s.rs`)

Original Rust port of the published ETC1S bit-stream format
(Binomial LLC, Basis Universal, Apache-2.0), written against the
reference transcoder. No code was copied; the bit-stream semantics
(Huffman table initialization, endpoint/selector codebook deltas,
endpoint prediction, move-to-front history, RLE runs) were derived
from the reference decoder's behavior and verified byte-exact on
eight real files — including a full 11-level mip chain — against that
transcoder's output. The ETC1-to-EAC-A8 conversion table (mirroring
`s_etc1_g_to_etc2_a8` of the reference transcoder) is transcribed
value-by-value; these 1024 entries are data of that Apache-2.0
reference implementation and are credited to Binomial LLC here. No
reference code is included.

The two `.ktx2` samples in `crates/re-io/tests/data/etc1s/` come from
the [KTX-Software](https://github.com/KhronosGroup/KTX-Software) test
suite (The Khronos Group, Apache-2.0); see `ATTRIBUTION.md` there.

## FBX test fixtures (`crates/re-io/tests/data/fbx/`)

Five binary `.fbx` samples copied from the
[ufbx](https://github.com/ufbx/ufbx) regression corpus (`data/`):
real exporter output from Blender, Maya and 3ds Max, used as import
test fixtures. ufbx and its data are dual-licensed MIT / Unlicense;
this use is under the MIT alternative (see `ATTRIBUTION.md` next to
the files).

> MIT License
>
> Copyright (c) 2020 Samuli Raivio
>
> Permission is hereby granted, free of charge, to any person obtaining
> a copy of this software and associated documentation files (the
> "Software"), to deal in the Software without restriction, including
> without limitation the rights to use, copy, modify, merge, publish,
> distribute, sublicense, and/or sell copies of the Software, and to
> permit persons to whom the Software is furnished to do so, subject to
> the following conditions:
>
> The above copyright notice and this permission notice shall be
> included in all copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
> EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
> MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
> IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
> CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
> TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
> SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

## Inter font (`assets/fonts/inter/`)

Inter by Rasmus Andersson, licensed under the SIL Open Font License
1.1. The full license text ships next to the font files
(`assets/fonts/inter/OFL.txt`).
