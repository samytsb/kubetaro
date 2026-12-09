# Bundled fonts

The app uses **Inter Tight** for the UI and **JetBrains Mono** for names, hosts, numbers
and raw messages. Both are variable fonts
under the SIL Open Font License 1.1. Expected file names
(`kd_tokens::fonts::EXPECTED_FONT_FILES`):

| File | Family | Weights | Licence text |
|---|---|---|---|
| `InterTight-Variable.ttf` | Inter Tight | 100 to 900 (`wght` axis) | `OFL-InterTight.txt` |
| `JetBrainsMono-Variable.ttf` | JetBrains Mono | 100 to 800 (`wght` axis) | `OFL-JetBrainsMono.txt` |

Without the files, the app falls back to the system fonts: SF Pro for the UI, SF Mono
then Menlo for mono (`kd_tokens::font_plan()`).

Provenance: the google/fonts repository at commit
`cc39c4c2c304bc368c9b7c311ea2bcc6013299fe`, files `ofl/intertight/InterTight[wght].ttf`
(SHA-256 `b81b73dcb64df3c230cabade7df6c5773bf863233f24c9ee51087519f1f88b6f`) and
`ofl/jetbrainsmono/JetBrainsMono[wght].ttf` (SHA-256
`48715a42ec242c21e9f02692891e147d022299a52e48d5e413e1a942193ffeda`), with each
directory's `OFL.txt`. Downloaded on 2026-11-16 and renamed only.

