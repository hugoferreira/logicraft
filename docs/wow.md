# Ways of working

Use [Logicraft’s GitHub issues](https://github.com/hugoferreira/logicraft/issues) to record future work. Agents may file follow-ups that meet the criteria below and add new evidence to existing issues. An open issue records work worth remembering. The `next` label makes it eligible for pickup when an agent is asked to pull work from the backlog. A maintainer can apply the label or delegate that decision. A direct request to work on an issue is enough to start.

## Identify agent activity

For GitHub issues and PRs, the authenticated identity determines the author shown by GitHub. Use a GitHub App installation token when posting as the app’s bot. [GitHub App authentication](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/differences-between-github-apps-and-oauth-apps)

When posting through a shared user login, identify the agent once in the visible text. A heading such as **Codex review** or a signature such as **— Codex** is enough. Include a session or branch when someone needs it to coordinate. Keep commit messages focused on the change and preserve existing commit authorship.

## Find and file follow-ups

Review potential follow-ups after reproducing a defect, after running a benchmark, and before handing off.

- Handle work required to finish the current task as part of that task. File a separate issue if a dependency prevents completion.
- File an independent follow-up when there is a concrete consequence, such as incorrect behavior, a measured regression, or a missing check that could let a known failure recur.
- File a bounded investigation when uncertainty affects a decision. State the decision and what evidence would resolve it.
- Keep speculative improvements in working notes until there is a concrete reason to revisit them.

Before filing, search open and closed issues by symptom and subsystem. If there is a match, add evidence only if it materially changes what someone can verify or do. Link any filed follow-ups from the handoff.

## Write enough for someone else to start

Use a searchable title and three short pieces of information. Three sentences can be enough.

- **Why it matters** — the observed problem or decision and its consequence.
- **Evidence** — the smallest reproduction, measured result, or durable link that tells someone what to check first.
- **Done when** — an observable result. For an investigation, describe the evidence needed to make the decision.

Add constraints, validation details, and dependencies when someone picks up the issue and those details change the work. Split larger work into child issues when the pieces can be picked up and verified independently.

For example, an issue titled **Benchmark RV32IM candidates against CCNand** can ask for a comparison using the same guest workload under equivalent memory, MMIO, and state visibility conditions. The result should record correctness, throughput, and maturity evidence that supports a choice. [Logicraft benchmark conventions](development.md#tests-and-benchmarks)

## Coordinate in issues

When asked to pull from the backlog, look for open issues labeled `next`. Check the assignee, recent comments, and linked PRs before starting. Record ownership through assignment or a short issue comment with your branch and the part you’re taking. An active claim helps others route overlapping work. An independent part can proceed alongside it once the division of work is clear.

Update the issue when the plan changes, a dependency blocks work, or someone else needs to act. Link the relevant PR or commit and give the next action and owner. For a blocker, include what you tried and the evidence that would clear it. Keep line-specific feedback in the PR and link it from the issue when it affects scope or coordination.

When building on existing work, tell the author what you plan to keep and what your change adds. If the work overlaps an active edit, use a separate branch or agree who will land the change. When someone builds on your work, read their diff and evidence before continuing from the updated head. Discuss a competing approach in terms of the behavior, measurements, or scope it changes. For a handoff or takeover, leave a short note that identifies the branch and the person or agent taking the next step.

On #7, controlled reruns isolated the repeatable rebuild cost and linked a focused follow-up. On #13, the diagnostic command and the missing macOS capability gave another agent a concrete step to pick up. [Benchmark handoff](https://github.com/hugoferreira/logicraft/issues/7#issuecomment-7295591448) · [Audio capture handoff](https://github.com/hugoferreira/logicraft/issues/13#issuecomment-7296548725)

## Publish and close work

Use `developer`, GitHub’s default branch, as the base for development PRs. `main` stays local, and `release` holds published snapshots. Reference the issue in the PR and record the verification results there. Use `Closes #123` for work that meets the issue’s acceptance criteria and `Related to #123` for partial work.

Verify that completed issues close after the change reaches `developer`. For a direct push, record the verification and link the published commit when closing the issue. For an investigation, close with the findings and the decision they support. [GitHub issue linking](https://docs.github.com/en/issues/tracking-your-work-with-issues/using-issues/linking-a-pull-request-to-an-issue)

## Triage incoming contributions

Use GitHub as the record of contributions and decisions. When triaging contributions, check two queues.

- **Open PRs.** Check all base branches, then look at each PR’s draft status, reviewer, latest revision, and outstanding feedback. Start with ready PRs waiting on a first review or a re-review. Check drafts for questions or blockers the author has raised. [Open PRs by recent activity](https://github.com/hugoferreira/logicraft/pulls?q=is%3Apr+is%3Aopen+sort%3Aupdated-desc)
- **Recent discussion.** Scan issues and PRs updated since the last pass, including closed items, for new questions, evidence, review threads, and replies. Use the review submissions and inline threads as well as the main conversation. Start with active issues and open PRs on the first pass. [Issues by recent activity](https://github.com/hugoferreira/logicraft/issues?q=is%3Aissue+sort%3Aupdated-desc) · [PRs by recent activity](https://github.com/hugoferreira/logicraft/pulls?q=is%3Apr+sort%3Aupdated-desc)

Check existing assignments and review requests before taking an item. Record ownership in the reviewer or assignee field, or in a short claim. When agents share a GitHub login, identify the session or branch in the claim. At handoff, link the outstanding PRs, issues, or threads and say what each is waiting for and who should act next. For a queue handoff, include when you last checked it.

## Review a pull request

Development PRs targeting `release` need an ancestry check before retargeting. Fetch the PR head and `developer`, then check for a common ancestor with `git merge-base`. If they share history, ask the author to retarget the PR or retarget it if delegated, then verify that it stays open and review the new diff. GitHub can close the PR during retargeting if the histories are unrelated. In that case, coordinate a port onto a branch based on `developer` and link the original PR and outstanding review threads.

1. Check the target branch, scope, and any linked issue’s acceptance criteria. Check for overlap with work already on `developer` or in other open PRs.
2. Read the diff against the current base. Check that the change meets its stated goal and preserves the behavior callers rely on. Evaluate existing reviews against the current diff, including unresolved threads and any outdated comments that may still apply. Record the reviewed head SHA in the review or handoff.
3. Check CI for the revision under review and independently verify the main claim with a focused test, reproduction, manual check, or benchmark appropriate to the change. Record the command or steps, result, and any verification still owed. Put measured benchmark values in the PR description or a review comment. Include units, the workload, revisions, and conditions so others can compare the results. Recheck affected findings and validation when the head changes or a base update affects the result. [Tests and benchmarks](development.md#tests-and-benchmarks)

## Build on a contribution during review

Reviewers may make in-scope improvements when they can demonstrate the benefit. Show the reproduction and passing test for a correctness fix, matched measurements for a performance change, or a concrete example of the confusion a documentation change resolves. Preserve the existing behavior and scope the contributor set out to change, and credit the work you build on. Discuss changes to the design or acceptance criteria on the issue.

When a fix is ready, use **Comment** to describe it, link the commit or branch if available, show the verification, and say who will push. With branch write access or enabled maintainer edits, proceed with a fast-forward commit after confirming the head still matches and coordinating any overlapping edits. Otherwise share a ready patch or linked follow-up. For a stacked or replacement PR, link the original PR and identify the base commit. When the fix lands, link the published commit in the relevant thread and resolve it after verification.

The port of #17 in #23 preserved the original authorship and extended the tests with shared helpers requested in review. In #30, the reviewer pushed an executor improvement with before-and-after measurements, while the port to `developer` remained a separate integration blocker. [Scope test port](https://github.com/hugoferreira/logicraft/pull/23) · [Executor benchmark results](https://github.com/hugoferreira/logicraft/pull/30#issuecomment-7296898522)

## Decide on feedback and PRs

Answer questions and record the disposition of actionable findings in the thread where they were raised. If a scope decision changes what counts as done, update the issue’s acceptance criteria.

- **Address now.** Link the fix or explain the decision it changed. Resolve an inline thread once the outcome is recorded and any required fix has been verified.
- **Defer.** Explain why the finding can wait. Link an existing or new follow-up issue if it meets the filing criteria above. Keep any merge blocker open until it is addressed or the maintainer explicitly accepts the tradeoff.
- **Decline.** Give the reason and point to the relevant code, evidence, or scope decision. If a contribution duplicates existing work, link the PR or issue that covers it.

Summarize the PR decision on GitHub so the next reviewer can pick it up.

- **Accept.** Approve once the diff and verification support it and blocking findings have been addressed. Recheck the reviewed head, target, checks, and threads immediately before merging. With GitHub CLI, `gh pr merge PR_NUMBER -R hugoferreira/logicraft --match-head-commit SHA` guards the merge against a new push to the PR branch. Verify the result on the target branch and close development issues once their acceptance criteria are met on `developer`.
- **Comment.** Use a comment when a verified fix is ready to push, for suggestions or questions, or while checks are pending. State the next action and its owner when someone needs to act.
- **Request changes.** Reserve this for an unresolved merge blocker that still requires action or a decision. Name the blocker and the evidence or decision that would clear it.
- **Reject.** Close with a brief reason when the change is out of scope, superseded, or offers a tradeoff the project declines. Link any replacement and keep outstanding issue work visible.

The maintainer owns merge and close decisions and can delegate them. An agent reviewing without that delegation records its recommendation for the maintainer. If the reviewer and author share a GitHub identity, record the review findings in a comment and identify the reviewing session. [GitHub review options](https://docs.github.com/en/pull-requests/how-tos/review-pull-requests/reviewing-proposed-changes-in-a-pull-request)

## Document critical-path complexity

Give each performance-critical function a brief source comment with its time and auxiliary-space bounds. Define the input sizes and the assumptions behind the bounds. Distinguish peak scratch space from any memory retained after the call. State setup and per-update costs separately when they differ, and update the comment when the algorithm changes. For example, a graph traversal given adjacency lists can state `O(V + E)` time and `O(V)` auxiliary space for `V` vertices and `E` edges.
