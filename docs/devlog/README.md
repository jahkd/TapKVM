# Dev log

One file per working day, `YYYY-MM-DD.md`, newest at the bottom of the file. Humans and agents both write here. It's the narrative that makes handover possible: what was attempted, what was found, how it was verified, and what is still open.

Keep entries short and factual. Link D-numbers, files and commits instead of repeating them. Logs of individual script runs stay in `logs/` (not committed); summarise anything important here.

## Template

```markdown
## <time or session title> — <who: name / agent>

**Goal:** one line.

**Done:**
- …

**Verified:** commands run and results (e.g. `scripts/check.sh` ✔, e2e 76/76).

**Found / decided:** bugs, surprises, D-numbers added.

**Open / next:** what the next person should pick up (also update docs/HANDOVER.md).
```
