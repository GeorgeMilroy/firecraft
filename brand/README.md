# FireCraft brand kit

Version 1.0. The guidelines are in [FireCraft-Brand.pdf](FireCraft-Brand.pdf): the idea behind the
identity, the logo, the icon, the colors, the typefaces, the interface style and the voice. Read them
before using anything here. The files are the kit as it was delivered; only this page was rewritten
for the repository.

| Folder | What it holds | Used by |
| --- | --- | --- |
| [`icons/`](icons) | The app icon, a square image with no corner cut: `FireCraft.png` is the original, the numbered files give the size in pixels, and `FireCraft.ico` holds 16 to 256 pixels | `cargo xtask icon --write` builds the app's icon files from the numbered images |
| [`logos/`](logos) | The full logo, and the one-color mark. `dark` is for dark backgrounds, `light` for light ones | The [README](../README.md) of the repository |
| [`web/`](web) | `firecraft.css`, the colors and type for a web page, and `GitHub.png`, the 1280 by 640 social preview | Pages about FireCraft; the preview is set by hand in the repository's settings |
| [`fonts/`](fonts) | Space Grotesk, Inter and DM Mono, each with its license | `web/firecraft.css`. The app embeds its own copies, listed in [crates/ui/assets/fonts](../crates/ui/assets/fonts/README.md) |

## In the app

- **Icon.** The window, the Windows program, the macOS app and the web page take their icon from
  `apps/firecraft/assets/icon/`. Those files are built, not edited: after changing an image in
  `icons/`, run `cargo xtask icon --write` and commit both. `cargo xtask ci` fails when they differ.
- **Colors, type and shape.** The app's design tokens follow the guidelines. They are listed in
  [spec 006, section 6](../docs/specs/006-app-shell-design-system.md#6-themes-and-tokens), with every
  place where the app needs a value the guidelines do not give.

## Rules that are easy to miss

- Use the full logo at 144 pixels wide or more. Below that, use the icon alone.
- Keep clear space around the logo of at least a quarter of the tile's width.
- Add no glow, outline or shadow, and do not cut the icon's corners: the system applies its own.
- Gold carries Coal text, and a view has one gold action.

FireCraft is an independent project, not affiliated with or endorsed by Google or Firebase. Do not
set its logo or icon beside Google's or Firebase's in a way that suggests otherwise.
