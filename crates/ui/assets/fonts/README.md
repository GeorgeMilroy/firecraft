# Embedded fonts

The app embeds these three font files and loads no font from the network (UX-065, SEC-071). Each
file is an unmodified copy of the upstream file named below. `NOTICE` at the repository root lists
their licenses, and each license text sits beside its font.

| File | Font and version | Source | SHA-256 |
| --- | --- | --- | --- |
| `InterVariable.ttf` | Inter 4.001 (variable: optical size, weight) | `ofl/inter/Inter[opsz,wght].ttf` in `github.com/google/fonts` at commit `dbfdcd6cf817c18d0ea706577a40d9c490f2d821` | `29160a80ff49ddcab2c97711247e08b1fab27a484a329ce8b813d820dc559031` |
| `JetBrainsMonoVariable.ttf` | JetBrains Mono 2.211 (variable: weight) | `ofl/jetbrainsmono/JetBrainsMono[wght].ttf` in `github.com/google/fonts` at commit `5b2a790a0441798066e4271b1052c4aa2237eeee` | `48715a42ec242c21e9f02692891e147d022299a52e48d5e413e1a942193ffeda` |
| `Lucide.ttf` | Lucide icons 1.94.0, the complete set | `font/lucide.ttf` in the npm package `lucide-static` 1.94.0 | `672c7f49000d124e71ed337d5265d1ce9e3746f943ce9acd5c40c875ce0b1d78` |

The license texts come from the same places: `OFL.txt` beside each font in `google/fonts`, and
`LICENSE` in the `lucide-static` package. All were fetched and compared on 2026-12-19.

The Inter and JetBrains Mono files are the builds that Google Fonts publishes. They are not
byte-for-byte the files in the two projects' own repositories, which are separate builds of the
same versions.

## Replacing a file

1. Fetch the new file from the same upstream place, at a named commit or package version.
2. Update the table above (version, source and SHA-256) and `NOTICE` in the same change.
3. For Lucide, compare the package's `font/codepoints.json` with the code points in
   `crates/ui/src/icons.rs`. The test of UX-065 proves that every code point has a glyph, but it
   cannot tell that a code point now draws a different icon.
4. Regenerate the image snapshots and show the before and after images in the pull request
   (QA-065).
