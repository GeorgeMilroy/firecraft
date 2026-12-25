# Embedded fonts

The app embeds these four font files and loads no font from the network (UX-065, SEC-071). Each
file is an unmodified copy of the upstream file named below. `NOTICE` at the repository root lists
their licenses; the texts, which About shows, are in `crates/ui-core/assets/licenses`.

| File | Font and version | Source | SHA-256 |
| --- | --- | --- | --- |
| `SpaceGrotesk-Bold.ttf` | Space Grotesk 2.000, bold | `700Bold/SpaceGrotesk_700Bold.ttf` in the npm package `@expo-google-fonts/space-grotesk` 0.4.1 | `8fb63865c6afd083723dc1775548306b7751f20397bebcb79646032c598c81b9` |
| `InterVariable.ttf` | Inter 4.001 (variable: optical size, weight) | `ofl/inter/Inter[opsz,wght].ttf` in `github.com/google/fonts` at commit `dbfdcd6cf817c18d0ea706577a40d9c490f2d821` | `29160a80ff49ddcab2c97711247e08b1fab27a484a329ce8b813d820dc559031` |
| `DMMono-Regular.ttf` | DM Mono 1.000, regular | `400Regular/DMMono_400Regular.ttf` in the npm package `@expo-google-fonts/dm-mono` 0.4.2 | `f98ada968dc3b6b2c08d3f5caaf266977df0bfe0929372b93df5a06cf2ace450` |
| `Lucide.ttf` | Lucide icons 1.94.0, the complete set | `font/lucide.ttf` in the npm package `lucide-static` 1.94.0 | `672c7f49000d124e71ed337d5265d1ce9e3746f943ce9acd5c40c875ce0b1d78` |

The license texts come from the same places: `OFL.txt` beside each font in `google/fonts`, and
`LICENSE` in the `lucide-static` package. Inter and Lucide were fetched and compared on 2026-12-19,
Space Grotesk and DM Mono on 2026-12-20.

Space Grotesk and DM Mono are the files of the [brand kit](../../../../brand/README.md), which are
the ones the named packages publish. Inter is the variable font, so that one file gives both
weights; the kit has it as a file for each weight. None of the three is byte-for-byte the file in its
project's own repository, which is a separate build of the same version.

## Replacing a file

1. Fetch the new file from the same upstream place, at a named commit or package version.
2. Update the table above (version, source and SHA-256) and `NOTICE` in the same change.
3. For Lucide, compare the package's `font/codepoints.json` with the code points in
   `crates/ui/src/icons.rs`. The test of UX-065 proves that every code point has a glyph, but it
   cannot tell that a code point now draws a different icon.
4. Regenerate the image snapshots and show the before and after images in the pull request
   (QA-065).
