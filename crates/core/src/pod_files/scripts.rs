//! What runs in the container. Each script is a constant: a path, a name or a size is one of
//! its arguments (`"$1"`, `"$2"`…), given to `sh` beside the script and never written in it,
//! so nothing in a name is ever read as a command. They keep to what the `sh` of BusyBox and
//! of Debian both know.
//!
//! An absolute path starts with `/` and a name gets `./` before it: none can be taken for an
//! option, whatever its first letter.

/// Nothing at the path.
pub(super) const NOT_FOUND: i32 = 44;
/// The path is not what the script needs (a folder, a file).
pub(super) const OTHER_KIND: i32 = 45;
/// The account of the container may not.
pub(super) const DENIED: i32 = 46;
/// A program is missing (`stat` for the list, `tar` for a folder).
pub(super) const NO_TOOL: i32 = 47;
/// The name was free when the popup opened, and is taken now.
pub(super) const TAKEN: i32 = 48;
/// Fewer bytes arrived than announced.
pub(super) const SHORT: i32 = 49;

/// Lists the folder `$1`, `$2` entries at most.
///
/// It writes parts that end with a NUL, the one byte no name and no link can hold. The first
/// letter says what a part is:
///
/// - `S`: the lines of `stat` for up to 100 entries, `/mode/size/time/uid/gid/user/group/./name`.
///   A name holds no `/`, so a line ends where the next one starts, new lines in the name or
///   not;
/// - `N` then `T`, for each link of them: its name, then where it says it leads;
/// - `L`: the same lines as `S`, of what the links lead to;
/// - `E`: the end, with three digits: whether there is more, whether the folder can be
///   written in, whether the image has `tar`.
pub(super) const LIST: &str = r#"[ -e "$1" ] || exit 44
[ -d "$1" ] || exit 45
[ -r "$1" ] && [ -x "$1" ] || exit 46
command -v stat >/dev/null || exit 47
cd "$1" || exit 46
show() {
  printf S
  stat -c '/%f/%s/%Y/%u/%g/%U/%G/%n' -- "$@" 2>/dev/null
  printf '\000'
  links=
  for f do
    [ -L "$f" ] || continue
    links=1
    printf 'N%s\000T' "$f"
    readlink -- "$f" 2>/dev/null
    printf '\000'
  done
  [ -n "$links" ] || return 0
  printf L
  stat -L -c '/%f/%s/%Y/%u/%g/%U/%G/%n' -- "$@" 2>/dev/null
  printf '\000'
}
max=$2 count=0 more=0 write=0 tar=0
set --
for f in * .[!.]* ..?*; do
  [ -e "./$f" ] || [ -L "./$f" ] || continue
  [ "$count" -lt "$max" ] || { more=1; break; }
  count=$((count + 1))
  set -- "$@" "./$f"
  [ "$#" -lt 100 ] || { show "$@"; set --; }
done
[ "$#" -eq 0 ] || show "$@"
[ -w . ] && write=1
command -v tar >/dev/null && tar=1
printf 'E%s%s%s\000' "$more" "$write" "$tar"
"#;

/// Writes the size of the file `$1` on one line, then its bytes.
pub(super) const READ_FILE: &str = r#"[ -e "$1" ] || exit 44
[ -f "$1" ] || exit 45
[ -r "$1" ] || exit 46
stat -L -c %s -- "$1" || exit 47
exec cat -- "$1"
"#;

/// Writes about how many KB the folder `$1` holds on one line (nothing when it takes `du`
/// too long to say), then the folder as an archive whose names all start with `./`.
pub(super) const READ_FOLDER: &str = r#"[ -e "$1" ] || exit 44
[ -d "$1" ] || exit 45
[ -r "$1" ] && [ -x "$1" ] || exit 46
command -v tar >/dev/null || exit 47
cd "$1" || exit 46
size=$(timeout 10 du -sk . 2>/dev/null)
printf '%s\n' "${size%%[!0-9]*}"
exec tar -cf - .
"#;

/// Writes `$3` bytes of its input in the folder `$1` as the file `$2`, with the rights `$4`
/// when it is new. `$5` is `new` or `replace`, as the popup said; `$6` a word nobody can
/// guess, for the name it has until it is whole.
///
/// The bytes go to a file beside the final one, which takes its place at the end only: a
/// connection that is cut leaves the old file as it was. The input may never end, on an old
/// cluster: `head` stops by itself.
pub(super) const WRITE_FILE: &str = r#"[ -d "$1" ] || exit 44
to=$1/$2 part=$1/.kubetaro-$6 mode=$4
[ -d "$to" ] && exit 45
[ -w "$1" ] || exit 46
if [ -e "$to" ] || [ -L "$to" ]; then
  [ "$5" = replace ] || exit 48
  mode=$(stat -L -c %a -- "$to" 2>/dev/null) || mode=$4
fi
trap 'rm -f -- "$part"' EXIT
trap 'exit 1' HUP INT TERM
( umask 077; set -C; : > "$part" ) || exit 1
if [ "$3" -gt 0 ]; then head -c "$3" > "$part" || exit 1; fi
[ "$(wc -c < "$part")" -eq "$3" ] || exit 49
chmod "$mode" "$part" && mv -f -- "$part" "$to" || exit 1
"#;

/// The command that runs `script` with `arguments`: `sh -c <script> sh <argument>…`.
pub(super) fn command(script: &str, arguments: &[&str]) -> Vec<String> {
    ["sh", "-c", script, "sh"]
        .iter()
        .chain(arguments)
        .map(|word| (*word).to_string())
        .collect()
}
