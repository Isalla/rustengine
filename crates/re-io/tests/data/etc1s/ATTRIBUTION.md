# ETC1S test fixtures

Both `.ktx2` files in this directory are copies from the
[KTX-Software](https://github.com/KhronosGroup/KTX-Software) test suite
(The Khronos Group, Apache-2.0):

- `alpha_simple_blze.ktx2` — 8×8 RGBA gradient, ETC1S (DFD model 163),
  one level, sRGB flag set in the DFD.
- `r8g8b8a8_srgb_mip_blze.ktx2` — 64×64 RGB, ETC1S, seven levels
  (full mip chain), sRGB transfer in the DFD.

They exercise the low-level ETC1S transcoder path: Huffman codebooks,
endpoint/selector palettes, the slice bit stream, and the EAC-A8 +
ETC1 block vectors handed to the `etc2` decoder. The expected pixel
values in `tests/tex.rs` were read back from a reference dump produced
with Binomial's Apache-2.0 reference transcoder (`basisu_transcoder`);
see `THIRD_PARTY_NOTICES.md` for the ETC1S attribution.
