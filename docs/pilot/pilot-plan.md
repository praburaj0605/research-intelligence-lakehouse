# Education research pilot plan (M7)

Status: ready to start once the entry checklist (section 6) is met. The software side is built; the items still open need a real cloud account, a tester and real people.

## 1. Purpose
Show that individual researchers and small research groups can do real education research on the platform, end to end, and learn what to fix before any institutional rollout. This follows the roadmap: pilot with researchers and groups first, institutions later.

## 2. Who
- 2 to 3 research groups, 4 to 10 people each. One organisation per group, so every group has its own admin, members, quotas and audit log.
- Per group: one organisation admin (owner), one data steward, researchers, and optionally a read-only reader or a guest collaborator with an end date.
- A pilot lead on our side holds a platform operator role. A second person holds the auditor role and reads the platform audit log weekly.

## 3. Workflows to prove
Each workflow is a story a researcher completes without our help. A workflow passes when two different people complete it unaided.

| # | Workflow | Where it lives in the product |
|---|---|---|
| W1 | Upload enrolment, attendance, assessment and survey files; see profiles and a sensitivity label | Upload, dataset page |
| W2 | Find a dataset by name or by meaning, and see its fields | Find datasets |
| W3 | Ask a question in the copilot, review the plan, approve it, read the evidence-linked answer | Copilot |
| W4 | Run a statistical analysis (group comparison or regression) with diagnostics, rerun on pinned data | Analyze |
| W5 | Write a query, save the result, export it where policy allows | Query |
| W6 | Build a report with a chart, freeze it, share it with the group | Reports |
| W7 | Add a colleague, give a team access to a restricted project, review access at the end of term | Members, Teams, Access |
| W8 | Import from the group's own database through a connector or the on-premises agent | Connections (optional) |

## 4. Onboarding runbook (per group)
1. Operator provisions the organisation in the Platform console, with the group admin's email and a plan. The admin signs in with that email and joins as owner.
2. If the group uses single sign-on: the admin claims the domain, publishes the DNS record, verifies it, then sets the SSO mapping. Teams can come from the identity provider, local, or both.
3. Admin sets quotas and the fair-share limit, and decides the organisation rules (multi-factor, exports, AI use). Platform rules apply on top.
4. Admin invites researchers; collaborators from outside are invited as guests with an end date.
5. Admin turns support access on only if the group wants it. Each request needs an owner's approval and is time-boxed and read-only.
6. Rehearsal first: load the synthetic data (`docs/pilot/synthetic_education_data.py`) into a throwaway organisation and walk W1 to W7. Real data goes in only after the rehearsal passes.

## 5. Data rules
- Real student data only with the group's written approval from their ethics board or data owner, and de-identified before upload where possible.
- Columns holding personal data get a sensitivity label; restricted tables stay out of the copilot prompt and out of exports.
- Each group chooses whether the copilot is on, and which provider.
- At the end: the group exports its projects, then the operator schedules deletion. Erasure runs after the grace period and produces a certificate.

## 6. Entry checklist (go or no-go)
- [ ] A reference deployment (`deploy/terraform`) is running on a real cloud account and its smoke test passes. **Open: needs cloud accounts.**
- [ ] Backup and restore drill done on that deployment (`deploy/drills`), with the time recorded. **Open.**
- [ ] The external penetration test is done and every high or critical finding is fixed (`docs/security/pentest-brief.md`). **Open: needs a tester.**
- [ ] Real-service checks done with test accounts: one connector, the AI provider, the key service (KI-038, KI-040 to KI-046). **Open.**
- [~] Rehearsal with synthetic data: W1, W2 and W5 pass automatically (`query.rs::pilot_rehearsal_...`). W3, W4, W6 and W7 need a person at the screen and the stats engine installed; run them on the reference deployment.
- [ ] Each group has signed the data rules in section 5. **Open: needs the groups.**
- [ ] Monitoring and an on-call contact named for the pilot window. **Open.**

## 7. Success criteria
- At least 5 of 7 core workflows (W1 to W7) pass for every group.
- No cross-organisation data exposure and no unexplained gap in the audit log.
- Median time from sign-in to first answer in the copilot under 30 minutes for a new researcher.
- Every statistic a group puts in a report can be reproduced from its pinned run.
- Users rate the product 4 of 5 or higher on "I could do my research work with this", in the end survey.

## 8. Feedback and support
- A weekly 30-minute call per group; a shared channel for questions; every issue gets an id and a label (bug, usability, missing feature).
- An in-session form is not built. Feedback is collected by the pilot lead from the call and the channel into one table.
- Severity rules: data exposure is stopped and fixed at once; a blocked workflow is fixed within two working days; the rest is ranked at the end.
- Usage comes from the platform Usage view (queries and active people per organisation).

## 9. Timeline
Weeks 0 to 1: onboarding and rehearsal. Weeks 2 to 7: groups work; weekly calls. Week 8: end survey, exports, deletion decisions, findings review. Total 8 weeks per wave.

## 10. Risks
| Risk | Answer |
|---|---|
| A group loads data it is not cleared to use | Written data rules before onboarding; restricted labels; the pilot lead checks the first upload |
| The AI provider produces a wrong answer that looks right | Answers link their evidence; claims are checked against results; the group reviews plans before approval |
| Too little real-service testing | The entry checklist does not allow a start without it |
| A group needs something we have not built (see the gap analysis) | Record it, do not promise it |
