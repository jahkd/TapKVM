#!/usr/bin/env bash
# Test of scripts/lib/check-tests.sh in a throwaway git repository with a release tag.
# Correct changes pass: a new test, a test that moved or has another name, a rule that is
# stricter. Each way to make the tests weaker must fail and be named: a test that is gone, in
# a comment or in a file that nothing includes, a new #[ignore] or #[cfg], a stage that is
# gone, fewer checks in a shell test, a lower limit. Also the exceptions, no tests at all,
# and a clone with no tags or no history, on a computer and in CI.
set -euo pipefail
cd "$(dirname "$0")/../.."
CHECK=$PWD/scripts/lib/check-tests.sh
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
n=0; ok() { n=$((n + 1)); }
unset CI
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.com
mkdir "$T/r"; cd "$T/r"
git init -q .
S=crates/a/src K=android/app/src/test/ATest.kt W=ios/app/TapKVMTests/ATests.swift G=scripts/check.sh E=scripts/lib/test-exceptions.txt
mkdir -p $S/deep crates/a/tests scripts/lib android/app/src/test ios/app/TapKVMTests
cat > $S/lib.rs <<'RS'
mod deep;
mod other;
pub fn lifetime<'a>(s: &'a str) -> &'a str { s.trim_matches('"') }
// #[test] fn in_a_comment() {}
const TEXT: &str = r#"#[test] fn in_a_string() { "#;
#[cfg(test)]
mod tests {
    #[test]
    fn adds() {
        assert_eq!(1 + 1, 2); // }
        assert!(rows().len() > 100, "rows");
    }
    #[tokio::test(flavor = "multi_thread")]
    #[should_panic(expected = "a } in a string")]
    async fn waits() {
        let _open = '{';
        assert!(ready().await);
    }
    #[test]
    #[ignore = "needs a port"]
    fn port() { assert!(open()); }
}
RS
printf '#[cfg(test)]\nmod inner {\n    #[test]\n    fn goes_deep() { assert!(deep()); }\n}\n' > $S/deep/mod.rs
printf '#[test]\nfn other_file() { assert!(other()); }\n' > $S/other.rs
printf '#[test]\nfn whole() { assert!(run()); }\n' > crates/a/tests/whole.rs
cat > $K <<'KT'
class ATest {
    @Test
    fun `a name with spaces`() = runTest {
        assertEquals("{", open("${name}"))
    }

    @Test fun short() { assertTrue(a()) }
}
KT
cat > $W <<'SW'
struct ATests {
    // @Test func inAComment() {}
    @Test func opens() throws {
        #expect(open("\(name) {") == 1)
    }

    @Test @MainActor func closes() async { #expect(closed()) }
    private func help() {}
}
SW
cat > $G <<'SH'
#!/bin/bash
st_attribution() { a; }
st_rust() {
  cargo llvm-cov report --fail-under-lines 93
  cargo clippy -- -D warnings
}
st_docs() { b; }
STAGES=(attribution)
add rust "Rust"
add docs "docs"
SH
cat > scripts/lib/test-x.sh <<'SH'
#!/bin/bash
fail() { echo "$*"; exit 1; }
[ -e a ] || fail "no a"
# [ -e b ] || fail "in a comment"
[ -e c ] || fail "no c"
if [ -e d ]; then fail "a d"; fi
SH
git add -A; git commit -qm base; git tag -a -m r server-v1.4.0
git commit -q --allow-empty -m next

run() { "$CHECK" "$T/r" > "$T/out" 2>&1; }
back() { git reset -q --hard && git clean -qfd; }
passes() { # passes WHAT: the check passes, then the files are as before
  run || { cat "$T/out" >&2; fail "refused: $1"; }
  ok; back
}
expect() { # expect WHAT LINE: the check fails and prints LINE
  if run; then fail "not found: $1"; fi
  grep -qF -- "$2" "$T/out" || { cat "$T/out" >&2; fail "$1: did not say: $2"; }
  ok
}
edit() { # edit FILE SED: no \n in the replacement, the sed of macOS does not know it
  sed "$2" "$1" > "$T/new"
  ! cmp -s "$1" "$T/new" || fail "the edit of $1 changes nothing: $2"
  cat "$T/new" > "$1"
}

run || { cat "$T/out" >&2; fail "the same files were refused"; }
grep -q "against server-v1.4.0: 6 Rust (6 .*, 2 Kotlin (2 .*, 3 stages (3 .*, 3 checks in 1 shell tests" "$T/out" || fail "the counts: $(cat "$T/out")"; ok

# Correct changes.
printf '#[test]\nfn one_more() {}\n' >> $S/other.rs; passes "a new test"
edit $S/other.rs 's/other_file/a_better_name/'; passes "another name"
git mv $S/other.rs $S/moved.rs; edit $S/lib.rs 's/mod other;/mod moved;/'; passes "a file with another name"
edit $S/lib.rs 's/^mod other;/mod other; mod late;/'
printf '#[test]\nfn new_name() {\n    // moved\n    assert!(\n        other() );\n}\n' > $S/late.rs; : > $S/other.rs
passes "a test in another file (not in git yet), with other spaces and a comment"
edit $S/lib.rs '/needs a port/d'; passes "an ignored test that runs now"
edit $S/lib.rs 's/> 100/> 200/'; edit $G 's/93/95/'; passes "stricter limits"
git mv scripts/lib/test-x.sh scripts/lib/test-y.sh; passes "a shell test with another name"
edit scripts/lib/test-x.sh '/no c/d'; printf '#!/bin/bash\n[ -e c ] || fail "no c"\n' > scripts/lib/test-y.sh; passes "a check in another shell test"
edit $G 's/st_docs/st_text/; s/add docs/add text/'; passes "a stage with another name"

# Tests that are gone.
edit $S/other.rs 's/^#\[test\]//'; expect "a test without #[test]" "removed $S/other.rs::other_file"; back
edit $S/lib.rs '/fn adds/,/^    }/s,^,//,; s,^    #\[test\]$,//&,'; expect "a test in a comment" "removed $S/lib.rs::tests::adds"; back
edit $S/lib.rs '/^mod other;/d'; expect "a file that nothing includes" "removed $S/other.rs::other_file"; back
edit $S/lib.rs '/^mod deep;/d'; expect "a folder that nothing includes" "removed $S/deep/mod.rs::inner::goes_deep"; back
rm crates/a/tests/whole.rs; expect "a file that is gone" "removed crates/a/tests/whole.rs::whole"; back
edit $S/other.rs 's/other_file/x/; s/other()/true/'; expect "another name and another body" "removed $S/other.rs::other_file"; back
# One new test does not stand in for two old ones.
printf '#[test]\nfn twin() { assert!(other()); }\n' >> $S/other.rs; git commit -qam twin; git tag -a -m r client-v1.4.1; git commit -q --allow-empty -m next
printf '#[test]\nfn single() { assert!(other()); }\n' > $S/other.rs
expect "two tests became one" "weaker than client-v1.4.1 (1)"; back
edit $K 's/@Test fun short/fun short/'; expect "a Kotlin test" "removed $K::ATest::short"; back
edit $K 's/a name with/no name with/; s/"{"/"}"/'; expect "a Kotlin test with spaces in its name" "removed $K::ATest::\`a name with spaces\`"; back
edit $G '/^add docs/d'; expect "a stage of the gate" "removed $G::st_docs"; back

# Tests that are off.
edit $S/lib.rs 's/^    #\[tokio/    #[ignore] &/'; expect "#[ignore]" "ignored $S/lib.rs::tests::waits"; back
edit $S/lib.rs 's/^    #\[tokio/    #[cfg_attr(unix, ignore)] &/'; expect "cfg_attr with ignore" "ignored $S/lib.rs::tests::waits"; back
edit $S/lib.rs 's/^#\[cfg(test)\]/#[cfg(any())]/'; expect "a module that is off" "ignored $S/lib.rs::tests::adds"; back
edit $S/lib.rs 's/^mod deep;/#[cfg(windows)] &/'; expect "a file for one system only" "ignored $S/deep/mod.rs::inner::goes_deep"; back
edit $S/other.rs 's/^#\[test\]/& #[ignore]/; s/other_file/y/'; expect "another name and off" "ignored $S/other.rs::y"; back
edit $K 's/^    @Test$/& @Ignore("later")/'; expect "@Ignore" "ignored $K::ATest::\`a name with spaces\`"; back
edit $K 's/^class/@Ignore &/'; expect "@Ignore on the class" "ignored $K::ATest::short"; back

# Shell tests and limits.
edit scripts/lib/test-x.sh '/no c/d'; expect "a shell check" "fewer scripts/lib/test-x.sh=2"; back
edit scripts/lib/test-x.sh 's/^\[ -e c/# &/'; expect "a shell check in a comment" "fewer scripts/lib/test-x.sh=2"; back
git rm -q scripts/lib/test-x.sh; mkdir -p scripts/lib; printf '#!/bin/bash\nfail "z"\n' > scripts/lib/test-z.sh
expect "a shell test that is gone" "fewer scripts/lib/test-x.sh=0"; back
edit $G 's/93/92/'; expect "the coverage limit" "limit coverage=92"; back
edit $G 's/ --fail-under-lines 93//'; expect "no coverage limit" "limit coverage=gone"; back
edit $G 's/ -- -D warnings//'; expect "warnings allowed" "limit warnings-check=0"; back
edit $S/lib.rs 's/> 100/> 9/'; expect "the floor in a test" "limit $S/lib.rs::tests::adds=9"; back

# Exceptions.
gone() { edit $S/other.rs '/other_file/,9d'; printf '%s\n' "$@" > $E; }
gone "# why" "" "removed $S/other.rs::other_file | the feature is gone" "removed $S/other.rs::twin | the feature is gone"
passes "exceptions with a reason"
gone "removed $S/other.rs::other_file |" "removed $S/other.rs::twin | gone"
expect "no reason" "$E:1: no reason: removed $S/other.rs::other_file"; back
gone "removed $S/other.rs::other_file" "removed $S/other.rs::twin | gone"
expect "no reason and no line" "$E:1: no reason"; back
gone "removed $S/other.rs::other_file | gone"
expect "one exception is for one test" "removed $S/other.rs::twin"; back
printf 'removed %s | gone\n' "$S/other.rs::other_file" > $E
expect "an exception that is not needed" "$E:1: not needed, remove it: removed $S/other.rs::other_file"; back
edit $G 's/93/80/'; echo "limit coverage=92 | a reason" > $E
expect "an exception for another number" "limit coverage=80"; back

# The base: a tag on HEAD is this release. A candidate and other tags are no releases.
git tag -a -m r server-v1.5.0; git tag -a -m r client-v1.5.0-rc.1 HEAD~1; git tag other HEAD~1
run || fail "with a tag on HEAD"; grep -q "against client-v1.4.1:" "$T/out" || fail "the base: $(cat "$T/out")"; ok

# A release of both parts: the tag of one part is on the commit below. It is this release too.
git tag -d server-v1.5.0 >/dev/null
git commit -q --allow-empty -m "Release server 1.5.0"; git tag -a -m r server-v1.5.0
git commit -q --allow-empty -m "Release client 1.5.0"; git tag -a -m r client-v1.5.0
run || fail "a release of both parts"; grep -q "against client-v1.4.1:" "$T/out" || fail "the base of a release of both parts: $(cat "$T/out")"; ok
git commit -q --allow-empty -m "Work after the release"
run || fail "after the release"; grep -q "against client-v1.5.0:" "$T/out" || fail "the base after the release: $(cat "$T/out")"; ok
git tag -d server-v1.5.0 client-v1.5.0 >/dev/null; git reset -q --hard HEAD~3; git tag -a -m r server-v1.5.0

# No tests found, on either side.
edit $W 's/@Test func opens/func opens/'; expect "a Swift test" "removed $W::ATests::opens"; back
edit $W 's/@Test @MainActor/@Test(.disabled("later")) @MainActor/'; expect "a disabled Swift test" "ignored $W::ATests::closes"; back
edit $K 's/@Test/@Check/'; expect "no tests at all" "found no Kotlin tests in this tree"; back
(cd "$T/r" && edit $K 's/@Test/@Check/' && git commit -qam none && git tag -a -m r v1.6.0 && git revert --no-edit HEAD >/dev/null)
expect "no tests in the release" "found no Kotlin tests in v1.6.0"
(cd "$T/r" && edit $W 's/@Test/@Check/' && git commit -qam none && git tag -a -m r v1.6.1 && git revert --no-edit HEAD >/dev/null)
expect "Swift files without tests in the release" "found no Swift tests in v1.6.1"
(cd "$T/r" && git rm -q $W && git commit -qm none && git tag -a -m r v1.6.2 && git revert --no-edit HEAD >/dev/null)
run || fail "a release from before the iOS app: $(cat "$T/out")"; ok

# No tags, or no history: said on a computer, a failure in CI.
git clone -q --no-tags "$T/r" "$T/bare"; git clone -q --depth 1 --no-tags "file://$T/r" "$T/shallow"
for c in "bare:no tag server-v*git fetch --tags" "shallow:this is a shallow clone*git fetch --unshallow --tags"; do
  why=${c#*:} fix=${c##*\*}; why=${why%\**}
  out=$("$CHECK" "$T/${c%%:*}" 2>&1) || fail "${c%%:*} on a computer: $out"
  case "$out" in *"NOT CHECKED: $why"*"$fix") ok ;; *) fail "${c%%:*}: $out" ;; esac
  if out=$(CI=true "$CHECK" "$T/${c%%:*}" 2>&1); then fail "${c%%:*} passed in CI"; fi
  case "$out" in *"NOT CHECKED: $why"*) ok ;; *) fail "${c%%:*} in CI: $out" ;; esac
done
echo "check of the tests: $n checks passed"
