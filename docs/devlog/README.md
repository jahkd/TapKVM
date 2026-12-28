# Dev log

One file for each working day, `YYYY-MM-DD.md`, with the newest entry at the bottom. The log tells the next person what was tried, what was found, how it was checked and what is still open.

- Keep an entry short and factual. Link D-numbers, files and commits, and do not repeat them.
- Do not write names of tools or assistants, private data or quotes of messages (rules 8 and 9 in [AGENTS.md](../../AGENTS.md)).
- The logs of the scripts are in `~/.cache/tapkvm/logs/`, outside the repository. Write the important results here.
- An entry is a record. Do not change the entries of earlier days.

## Template

```markdown
## <topic of the session>

**Goal:** one line.

**Done:**
- …

**Verified:** commands and results, for example `scripts/check.sh --e2e` passed.

**Found / decided:** faults, surprises, new D-numbers.

**Open / next:** what the next person does (also update docs/HANDOVER.md).
```
