# Send a task back

When the result of a task is not correct, send back that task only. Do not send back the other tasks of its plan.

1. Save the proof of the fault in the work folder of the task: a log, a test output or a diff. `skiff ledger dir UID` prints the folder.
2. Set the task pending: `skiff ledger update UID --state pending`. If its pane is gone, add `--pane S`.
3. Write the note in these five lines:

       UNIT      the task uid and its title
       VERDICT   failed or incomplete
       REASON    the cause, in one sentence
       EVIDENCE  the path of the proof in the work folder
       SCOPE     the files or the step that the agent may change

4. Send it: `skiff ledger send UID --enter -`, with the note on stdin. Add the line `Write your result to PATH.`: a text of your own does not get the path.

- EVIDENCE is a path. Do not paste the output into the note.
- SCOPE is necessary. The agent changes nothing outside it.
- Skiff does not read the note. It sends the text as it is.
