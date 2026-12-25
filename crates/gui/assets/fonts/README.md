# Embedded fonts

The GPUI interface embeds these six font files and loads no font from the network or the disk
(UX-065, SEC-071). `NOTICE` at the repository root lists their licenses, and each license text
sits beside its font.

| File | Font and version | Source | SHA-256 |
| --- | --- | --- | --- |
| `Inter-Regular.ttf` | Inter 4.001, regular | `Inter_400Regular.ttf` of the [brand kit](../../../../brand/README.md), unmodified | `a414b48aa577ef2c62ebb135341ddeef33ee26a4f5dc9f787f93c1aab08ebb50` |
| `Inter-SemiBold.ttf` | Inter 4.001, semibold | Made from Inter's variable font, see below | `a6d53bbab655860915c33f51993602977ea66a7b856a4217e1949b55f0eb5642` |
| `Inter-Bold.ttf` | Inter 4.001, bold | `Inter_700Bold.ttf` of the brand kit, unmodified | `fbe825cbfc749317f57a1433d3905aa9d3f388732fd29b8e8a36f34845e3bc3e` |
| `SpaceGrotesk-Bold.ttf` | Space Grotesk 2.000, bold | `SpaceGrotesk_700Bold.ttf` of the brand kit, unmodified | `8fb63865c6afd083723dc1775548306b7751f20397bebcb79646032c598c81b9` |
| `DMMono-Regular.ttf` | DM Mono 1.000, regular | `DMMono_400Regular.ttf` of the brand kit, unmodified | `f98ada968dc3b6b2c08d3f5caaf266977df0bfe0929372b93df5a06cf2ace450` |
| `Lucide.ttf` | Lucide icons 1.94.0, the complete set | `font/lucide.ttf` in the npm package `lucide-static` 1.94.0, unmodified | `672c7f49000d124e71ed337d5265d1ce9e3746f943ce9acd5c40c875ce0b1d78` |

Inter is here as a file for each weight, and not as the variable font: the text system of the
toolkit on Linux and the web takes a face's weight from the file and does not set the weight axis
(ADR-0019), so that the variable font would draw every weight as regular.

## Inter SemiBold

The brand kit has no semibold file. This one is a static instance of the variable font
`ofl/inter/Inter[opsz,wght].ttf` in `github.com/google/fonts` at commit
`dbfdcd6cf817c18d0ea706577a40d9c490f2d821` (SHA-256
`29160a80ff49ddcab2c97711247e08b1fab27a484a329ce8b813d820dc559031`), at weight 600 and optical size
14, made on 2026-12-22 with `fontTools.varLib.instancer` 4.68.0. The outlines are those of the
variable font at that place; the family and style names and the weight class were set to match. It
is a modified version in the sense of the SIL Open Font License and stays under it. The font
declares no reserved font name.

## Replacing a file

Fetch the new file from the same upstream place, at a named commit or package version. Update the
table above and `NOTICE` in the same change, compare the code points in `crates/gui/src/icons.rs`
with the package's `font/codepoints.json` for Lucide, and regenerate the pictures. Make Inter
SemiBold again whenever Inter changes.
