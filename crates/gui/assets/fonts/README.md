# Embedded fonts

The GPUI interface embeds these six font files and loads no font from the network or the disk
(UX-065, SEC-071). `NOTICE` at the repository root lists their licenses, and each license text
sits beside its font.

| File | Font and version | Source | SHA-256 |
| --- | --- | --- | --- |
| `Inter-Regular.ttf` | Inter 4.001, regular | `Inter_400Regular.ttf` of the [brand kit](../../../../brand/README.md), unmodified | `a414b48aa577ef2c62ebb135341ddeef33ee26a4f5dc9f787f93c1aab08ebb50` |
| `Inter-SemiBold.ttf` | Inter 4.001, semibold | Made from `crates/ui/assets/fonts/InterVariable.ttf`, see below | `a6d53bbab655860915c33f51993602977ea66a7b856a4217e1949b55f0eb5642` |
| `Inter-Bold.ttf` | Inter 4.001, bold | `Inter_700Bold.ttf` of the brand kit, unmodified | `fbe825cbfc749317f57a1433d3905aa9d3f388732fd29b8e8a36f34845e3bc3e` |
| `SpaceGrotesk-Bold.ttf`, `DMMono-Regular.ttf`, `Lucide.ttf` | As in the present interface | The same files as in [crates/ui/assets/fonts](../../../ui/assets/fonts/README.md), whose table gives their source and SHA-256 | |

Inter is here as a file for each weight, and not as the variable font: the text system of the
toolkit on Linux and the web takes a face's weight from the file and does not set the weight axis
(ADR-0019), so that the variable font would draw every weight as regular.

## Inter SemiBold

The brand kit has no semibold file. This one is a static instance of the variable font the present
interface embeds, at weight 600 and optical size 14, made on 2026-12-22 with
`fontTools.varLib.instancer` 4.68.0. The outlines are those of the variable font at that place; the
family and style names and the weight class were set to match. It is a modified version in the sense
of the SIL Open Font License and stays under it. The font declares no reserved font name.

## Replacing a file

As in [crates/ui/assets/fonts](../../../ui/assets/fonts/README.md): update the table and `NOTICE`
in the same change, compare the code points in `crates/gui/src/icons.rs` for Lucide, and
regenerate the pictures. Make Inter SemiBold again whenever Inter changes.
