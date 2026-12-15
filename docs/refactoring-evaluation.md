# Evaluating refactoring detection against RefactoringMiner

Design: [refactoring-detection.md](refactoring-detection.md) §7.2 and §7.3.
RefactoringMiner (RM) is a strong oracle for Java and Python, a usable but
unvalidated one for TypeScript, and none for Rust and Pharo. It is not ground
truth: disagreements are sampled and labelled by hand.

The harness is test-only: `crates/model-refactor/tests/common/rm.rs` (RM JSON
importer, alias mapping, matching, tallies; tested by `tests/rm_harness.rs`
on synthetic input) and the example `examples/rm_compare.rs`. Nothing in it
runs an indexer, RM or `model build`: **you** run the commands below, on
checkouts you own, never on `../Structure/fixtures` through the agent.

## 1. Commands

Pick a repository clone `$REPO` and a list of commits `$SHAS` (one per line,
for example `git -C $REPO log -M --diff-filter=R --format=%H -n 200 -- src`).
`$OUT` is a scratch directory.

```sh
# 1. RefactoringMiner, one commit at a time (CLI of the RM release you use).
mkdir -p $OUT/rm
for sha in $(cat $SHAS); do
  RefactoringMiner -c $REPO $sha -json $OUT/rm/$sha.json
done
# Merge the per-commit files into one {"commits": [...]} document.
jq -s '{commits: [.[].commits[]]}' $OUT/rm/*.json > $OUT/rm.json

# 2. Two models per commit: the parent (before) and the commit (after),
#    through git worktrees. Fingerprints are needed by the content operators.
for sha in $(cat $SHAS); do
  mkdir -p $OUT/pairs/$sha
  for side in before after; do
    rev=$sha; [ $side = before ] && rev=$sha^
    git -C $REPO worktree add --detach $OUT/wt-$side $rev
    cargo run --release -p model-cli -- build $OUT/wt-$side \
      --fingerprints --reindex never --out $OUT/pairs/$sha/$side.bin
    git -C $REPO worktree remove --force $OUT/wt-$side
  done
done

# 3. Compare.
cargo run --release -p model-refactor --example rm_compare -- \
  $OUT/rm.json --pairs $OUT/pairs --json $OUT/compare.json --markdown $OUT/compare.md
```

`--reindex never` builds from tree-sitter (and any index already cached);
use the same options for both sides. For a single commit, give the two model
files instead of a directory:

```sh
cargo run --release -p model-refactor --example rm_compare -- \
  rm.json --before before.bin --after after.bin --commit <sha>
```

`--pairs DIR` expects `DIR/<commit>/before.*` and `after.*` (JSON or binary
models); the directory name may be a prefix of the commit id. Commits of the
RM file without a pair are listed under `skipped_commits`. `--profiles FILE`
(repeatable) replaces the bundled profiles. JSON goes to stdout (or `--json`),
markdown to stderr (or `--markdown`, `-` for stdout).

## 2. What is compared

- **RM type to operator.** The RM type name is looked up in the
  `refactoringminer` aliases of the catalogue (`Rename Method`, `Move Class`,
  `Extract Method`...). A type with no alias, or only aliases of operators this
  crate does not implement, is reported under `not_looked_for` with its count
  and is excluded from recall.
- **Match.** An RM refactoring matches a step when the step's operator (or one
  of a composite's operators) is among the mapped ones and each non-empty side
  has a location (file, 1-based inclusive lines) overlapped by a role of the
  step on that side. A role without a range (a file) matches on the file alone.
- Steps of an operator with no RM alias cannot be judged: they are counted in
  `unjudged_steps`, not in precision; the `exact` ones are also listed in
  `unjudged_exact_steps` (and in the markdown), since `exact_wrong` cannot see
  them and they must be checked by hand.

## 3. Metrics

| Metric | Meaning |
|---|---|
| `steps` | our steps whose operator RM can name |
| `true_positive` | such steps matching at least one RM refactoring |
| `false_positive` | such steps no RM refactoring matches (listed with their roles) |
| precision | `true_positive / steps` |
| `expected` | RM refactorings of types we look for |
| `recalled` | those matched by at least one of our steps (unmatched ones are listed as false negatives) |
| recall | `recalled / expected` |

Tables: `per_operator`; `per_confidence` (`exact`, `likely`, `low`: precision of
the steps at that level, recall of the RM refactorings found by a step **at
that level or above**, so the `low` row is the total recall); and
`per_operator_confidence` (precision only). `exact_wrong` is the number of
`exact` false positives.

## 4. Targets

From the design (§7.3, §9 PR 5):

- **`exact` wrong = 0** on every labelled set: a review fold relies on it. Any
  `exact` false positive is first checked by hand (RM can miss a real one) and,
  if ours is wrong, is a bug to fix before anything else.
- `likely` and `low` are allowed to be wrong; their precision is reported, not
  asserted.
- Recall is reported per operator and language and compared with RM's published
  numbers; RM misses (our steps RM does not know) are sampled and labelled.
- Sets: RM's Java oracle commits (precision and recall), jpetstore-6 and
  spring-boot-realworld (precision, noise), angular-realworld and a vscode
  sample (TypeScript), a Python project with RM's Python oracle (design §7.2).
