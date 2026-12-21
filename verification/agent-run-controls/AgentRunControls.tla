---------------------------- MODULE AgentRunControls ----------------------------
EXTENDS Naturals, Sequences

CONSTANT MaxTools

VARIABLES
    phase,
    stopRequested,
    proposed,
    outcome,
    pauseIntent,
    loopExists,
    pauseRequested,
    cancelled,
    loopDone,
    tool,
    mailbox,
    events,
    ran,
    recorded

vars == <<phase, stopRequested, proposed, outcome, pauseIntent, loopExists, pauseRequested, cancelled,
          loopDone, tool, mailbox, events, ran, recorded>>

Init ==
    /\ phase = "running"
    /\ stopRequested = FALSE
    /\ proposed = "none"
    /\ outcome = "none"
    /\ pauseIntent = FALSE
    /\ loopExists = FALSE
    /\ pauseRequested = FALSE
    /\ cancelled = FALSE
    /\ loopDone = FALSE
    /\ tool = "none"
    /\ mailbox = <<>>
    /\ events = <<>>
    /\ ran = 0
    /\ recorded = 0

CoordinatorCreatesLoop ==
    /\ ~loopExists /\ ~loopDone /\ ~cancelled
    /\ loopExists' = TRUE
    /\ pauseRequested' = pauseIntent
    /\ UNCHANGED <<phase, stopRequested, proposed, outcome, pauseIntent, cancelled, loopDone, tool, mailbox, events, ran, recorded>>

TurnCancelledBeforeLoop ==
    /\ ~loopExists /\ ~loopDone /\ cancelled
    /\ loopDone' = TRUE
    /\ UNCHANGED <<phase, stopRequested, proposed, outcome, pauseIntent, loopExists, pauseRequested, cancelled, tool, mailbox, events, ran, recorded>>

LoopReceivesMessage ==
    /\ mailbox /= <<>>
    /\ pauseRequested' = (Head(mailbox) = "pause")
    /\ mailbox' = Tail(mailbox)
    /\ UNCHANGED <<phase, stopRequested, proposed, outcome, pauseIntent, loopExists, cancelled, loopDone, tool, events, ran, recorded>>

LoopStartsTool ==
    /\ loopExists /\ ~loopDone /\ ~cancelled /\ ~pauseRequested
    /\ tool = "none" /\ ran < MaxTools
    /\ tool' = "pending"
    /\ events' = Append(events, "toolCallStarted")
    /\ UNCHANGED <<phase, stopRequested, proposed, outcome, pauseIntent, loopExists, pauseRequested, cancelled, loopDone, mailbox, ran, recorded>>

ToolRuns ==
    /\ tool = "pending" /\ ~cancelled
    /\ tool' = "none"
    /\ ran' = ran + 1
    /\ events' = Append(events, "toolCallFinished")
    /\ UNCHANGED <<phase, stopRequested, proposed, outcome, pauseIntent, loopExists, pauseRequested, cancelled, loopDone, mailbox, recorded>>

ToolSkippedAfterCancel ==
    /\ tool = "pending" /\ cancelled
    /\ tool' = "none"
    /\ UNCHANGED <<phase, stopRequested, proposed, outcome, pauseIntent, loopExists, pauseRequested, cancelled, loopDone, mailbox, events, ran, recorded>>

LoopFinishes ==
    /\ loopExists /\ ~loopDone /\ tool = "none"
    /\ (cancelled \/ ~pauseRequested)
    /\ loopDone' = TRUE
    /\ UNCHANGED <<phase, stopRequested, proposed, outcome, pauseIntent, loopExists, pauseRequested, cancelled, tool, mailbox, events, ran, recorded>>

MainRecordsStep ==
    /\ events /= <<>>
    /\ events' = Tail(events)
    /\ recorded' = recorded + IF Head(events) = "toolCallFinished" THEN 1 ELSE 0
    /\ UNCHANGED <<phase, stopRequested, proposed, outcome, pauseIntent, loopExists, pauseRequested, cancelled, loopDone, tool, mailbox, ran>>

UserPauses ==
    /\ phase = "running"
    /\ phase' = "paused"
    /\ mailbox' = IF loopExists THEN Append(mailbox, "pause") ELSE mailbox
    /\ pauseIntent' = TRUE
    /\ UNCHANGED <<stopRequested, proposed, outcome, loopExists, pauseRequested, cancelled, loopDone, tool, events, ran, recorded>>

UserResumes ==
    /\ phase = "paused"
    /\ phase' = "running"
    /\ mailbox' = IF loopExists THEN Append(mailbox, "resume") ELSE mailbox
    /\ pauseIntent' = FALSE
    /\ UNCHANGED <<stopRequested, proposed, outcome, loopExists, pauseRequested, cancelled, loopDone, tool, events, ran, recorded>>

UserStops ==
    /\ phase \in {"running", "paused", "stopping", "finalizing"}
    /\ ~stopRequested
    /\ stopRequested' = TRUE
    /\ phase' = IF phase = "finalizing" THEN "finalizing" ELSE "stopping"
    /\ cancelled' = TRUE
    /\ UNCHANGED <<proposed, outcome, pauseIntent, loopExists, pauseRequested, loopDone, tool, mailbox, events, ran, recorded>>

BeginFinalization ==
    /\ loopDone /\ events = <<>>
    /\ phase \in {"running", "paused", "stopping"}
    /\ phase' = "finalizing"
    /\ proposed' = IF cancelled THEN "stopped" ELSE "completed"
    /\ UNCHANGED <<stopRequested, outcome, pauseIntent, loopExists, pauseRequested, cancelled, loopDone, tool, mailbox, events, ran, recorded>>

CommitFinalization ==
    /\ phase = "finalizing"
    /\ phase' = "committed"
    /\ outcome' = IF stopRequested THEN "stopped" ELSE proposed
    /\ UNCHANGED <<stopRequested, proposed, pauseIntent, loopExists, pauseRequested, cancelled, loopDone, tool, mailbox, events, ran, recorded>>

Report ==
    /\ phase = "committed"
    /\ phase' = "reported"
    /\ UNCHANGED <<stopRequested, proposed, outcome, pauseIntent, loopExists, pauseRequested, cancelled, loopDone, tool, mailbox, events, ran, recorded>>

Done ==
    /\ phase = "reported"
    /\ UNCHANGED vars

Next ==
    \/ CoordinatorCreatesLoop
    \/ TurnCancelledBeforeLoop
    \/ LoopReceivesMessage
    \/ LoopStartsTool
    \/ ToolRuns
    \/ ToolSkippedAfterCancel
    \/ LoopFinishes
    \/ MainRecordsStep
    \/ UserPauses
    \/ UserResumes
    \/ UserStops
    \/ BeginFinalization
    \/ CommitFinalization
    \/ Report
    \/ Done

Spec == Init /\ [][Next]_vars

PauseReachesLoop ==
    (phase = "paused" /\ loopExists /\ mailbox = <<>>) => pauseRequested

ReportCountsEveryAction ==
    phase = "reported" => recorded >= ran

StopIsHonest ==
    (phase = "reported" /\ stopRequested) => outcome = "stopped"

MailboxBound == Len(mailbox) <= 2
=============================================================================
