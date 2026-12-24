# Bundled fonts

The app uses **Inter Tight** for the UI and **JetBrains Mono** for names, hosts, numbers
and raw messages. Both are variable fonts
under the SIL Open Font License 1.1. Expected file names
(`kd_tokens::fonts::EXPECTED_FONT_FILES`):

| File | Family | Weights | Licence text |
|---|---|---|---|
| `InterTight-Variable.ttf` | Inter Tight | 100 to 900 (`wght` axis) | `OFL-InterTight.txt` |
| `JetBrainsMono-Variable.ttf` | JetBrains Mono | 100 to 800 (`wght` axis) | `OFL-JetBrainsMono.txt` |

The look of `DESIGN.md`, the one the app moves to screen by screen, has two
families of its own: **Mona Sans** for the interface, chosen for its width axis, and
**Spline Sans Mono** for what a machine wrote. They are variable fonts under the same
licence, held in the binary (`kd_tokens::fonts::EMBEDDED_FONTS`):

| File | Family | Axes | Licence text |
|---|---|---|---|
| `MonaSans-Variable.ttf` | Mona Sans | `wght` 200 to 900, `wdth` 75 to 125 | `OFL-MonaSans.txt` |
| `SplineSansMono-Variable.ttf` | Spline Sans Mono | `wght` 300 to 700 | `OFL-SplineSansMono.txt` |

"Mona" is a Reserved Font Name: the file ships as it is. A modified copy, a subset
included, could not keep the name.

Without the files of the first table, the app falls back to the system fonts: SF Pro for the UI, SF Mono
then Menlo for mono (`kd_tokens::font_plan()`).

Provenance of Inter Tight and JetBrains Mono: the google/fonts repository at commit
`cc39c4c2c304bc368c9b7c311ea2bcc6013299fe`, files `ofl/intertight/InterTight[wght].ttf`
(SHA-256 `b81b73dcb64df3c230cabade7df6c5773bf863233f24c9ee51087519f1f88b6f`) and
`ofl/jetbrainsmono/JetBrainsMono[wght].ttf` (SHA-256
`48715a42ec242c21e9f02692891e147d022299a52e48d5e413e1a942193ffeda`), with each
directory's `OFL.txt`. Downloaded on 2026-11-16 and renamed only.

Provenance of Mona Sans and Spline Sans Mono: the google/fonts repository at commit
`ba5b6e57f9ba58c967fbe54dafb5eaa12fcc77c9`. Downloaded on 2026-12-22 and renamed only.

| File here | File there | SHA-256 |
|---|---|---|
| `MonaSans-Variable.ttf` | `ofl/monasans/MonaSans[wdth,wght].ttf` | `fd6e79634b5ae804a45aac7e2e3c2a325b41291fba59034f4732b0135b8475b3` |
| `OFL-MonaSans.txt` | `ofl/monasans/OFL.txt` | `9261dcb61fb5e3c587d50d7a9fdae12bc7422d8822d7ac06b8f34550479575de` |
| `SplineSansMono-Variable.ttf` | `ofl/splinesansmono/SplineSansMono[wght].ttf` | `e20c1df32aa2f886e828cfcc81ca5c405d3f3b160990f6b892923e2e449bf525` |
| `OFL-SplineSansMono.txt` | `ofl/splinesansmono/OFL.txt` | `4abb88162e4c0c5f9fc6c2f15d7085f7b7e27fd89f541a13488e1bcb829bde3f` |
