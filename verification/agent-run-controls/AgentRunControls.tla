---------------------------- MODULE AgentRunControls ----------------------------
EXTENDS Naturals, Sequences

CONSTANTS MaxTools, MaxSteers, CallsPerReply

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
    recorded,
    steersSent,
    steerCount,
    queued,
    replyEpoch,
    staleStarted

steerVars == <<steersSent, steerCount, queued, replyEpoch, staleStarted>>

vars == <<phase, stopRequested, proposed, outcome, pauseIntent, loopExists, pauseRequested, cancelled,
          loopDone, tool, mailbox, events, ran, recorded, steerVars>>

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
    /\ steersSent = 0
    /\ steerCount = 0
    /\ queued = 0
    /\ replyEpoch = 0
    /\ staleStarted = FALSE

CoordinatorCreatesLoop ==
    /\ ~loopExists /\ ~loopDone /\ ~cancelled
    /\ loopExists' = TRUE
    /\ pauseRequested' = pauseIntent
    /\ UNCHANGED <<phase, stopRequested, proposed, outcome, pauseIntent, cancelled, loopDone, tool, mailbox, events, ran, recorded, steerVars>>

TurnCancelledBeforeLoop ==
    /\ ~loopExists /\ ~loopDone /\ cancelled
    /\ loopDone' = TRUE
    /\ UNCHANGED <<phase, stopRequested, proposed, outcome, pauseIntent, loopExists, pauseRequested, cancelled, tool, mailbox, events, ran, recorded, steerVars>>

LoopReceivesMessage ==
    /\ mailbox /= <<>>
    /\ pauseRequested' = IF Head(mailbox) = "steer" THEN pauseRequested ELSE Head(mailbox) = "pause"
    /\ steerCount' = IF Head(mailbox) = "steer" THEN steerCount + 1 ELSE steerCount
    /\ mailbox' = Tail(mailbox)
    /\ UNCHANGED <<phase, stopRequested, proposed, outcome, pauseIntent, loopExists, cancelled, loopDone, tool, events, ran, recorded,
                   steersSent, queued, replyEpoch, staleStarted>>

LoopModelReturns ==
    /\ loopExists /\ ~loopDone /\ ~cancelled /\ ~pauseRequested
    /\ tool = "none" /\ queued = 0 /\ ran < MaxTools
    /\ queued' = CallsPerReply
    /\ replyEpoch' = steerCount
    /\ UNCHANGED <<phase, stopRequested, proposed, outcome, pauseIntent, loopExists, pauseRequested, cancelled, loopDone, tool, mailbox,
                   events, ran, recorded, steersSent, steerCount, staleStarted>>

LoopDropsSupersededCalls ==
    /\ queued > 0 /\ replyEpoch /= steerCount
    /\ queued' = 0
    /\ UNCHANGED <<phase, stopRequested, proposed, outcome, pauseIntent, loopExists, pauseRequested, cancelled, loopDone, tool, mailbox,
                   events, ran, recorded, steersSent, steerCount, replyEpoch, staleStarted>>

LoopStartsTool ==
    /\ loopExists /\ ~loopDone /\ ~cancelled /\ ~pauseRequested
    /\ tool = "none" /\ ran < MaxTools
    /\ queued > 0 /\ replyEpoch = steerCount
    /\ queued' = queued - 1
    /\ staleStarted' = (staleStarted \/ replyEpoch /= steerCount)
    /\ tool' = "pending"
    /\ events' = Append(events, "toolCallStarted")
    /\ UNCHANGED <<phase, stopRequested, proposed, outcome, pauseIntent, loopExists, pauseRequested, cancelled, loopDone, mailbox, ran, recorded,
                   steersSent, steerCount, replyEpoch>>

UserSteers ==
    /\ phase \in {"running", "paused"}
    /\ steersSent < MaxSteers
    /\ steersSent' = steersSent + 1
    /\ mailbox' = IF loopExists THEN Append(mailbox, "steer") ELSE mailbox
    /\ UNCHANGED <<phase, stopRequested, proposed, outcome, pauseIntent, loopExists, pauseRequested, cancelled, loopDone, tool, events, ran, recorded,
                   steerCount, queued, replyEpoch, staleStarted>>

ToolRuns ==
    /\ tool = "pending" /\ ~cancelled
    /\ tool' = "none"
    /\ ran' = ran + 1
    /\ events' = Append(events, "toolCallFinished")
    /\ UNCHANGED <<phase, stopRequested, proposed, outcome, pauseIntent, loopExists, pauseRequested, cancelled, loopDone, mailbox, recorded, steerVars>>

ToolSkippedAfterCancel ==
    /\ tool = "pending" /\ cancelled
    /\ tool' = "none"
    /\ UNCHANGED <<phase, stopRequested, proposed, outcome, pauseIntent, loopExists, pauseRequested, cancelled, loopDone, mailbox, events, ran, recorded, steerVars>>

LoopFinishes ==
    /\ loopExists /\ ~loopDone /\ tool = "none"
    /\ (cancelled \/ ~pauseRequested)
    /\ loopDone' = TRUE
    /\ UNCHANGED <<phase, stopRequested, proposed, outcome, pauseIntent, loopExists, pauseRequested, cancelled, tool, mailbox, events, ran, recorded, steerVars>>

MainRecordsStep ==
    /\ events /= <<>>
    /\ events' = Tail(events)
    /\ recorded' = recorded + IF Head(events) = "toolCallFinished" THEN 1 ELSE 0
    /\ UNCHANGED <<phase, stopRequested, proposed, outcome, pauseIntent, loopExists, pauseRequested, cancelled, loopDone, tool, mailbox, ran, steerVars>>

UserPauses ==
    /\ phase = "running"
    /\ phase' = "paused"
    /\ mailbox' = IF loopExists THEN Append(mailbox, "pause") ELSE mailbox
    /\ pauseIntent' = TRUE
    /\ UNCHANGED <<stopRequested, proposed, outcome, loopExists, pauseRequested, cancelled, loopDone, tool, events, ran, recorded, steerVars>>

UserResumes ==
    /\ phase = "paused"
    /\ phase' = "running"
    /\ mailbox' = IF loopExists THEN Append(mailbox, "resume") ELSE mailbox
    /\ pauseIntent' = FALSE
    /\ UNCHANGED <<stopRequested, proposed, outcome, loopExists, pauseRequested, cancelled, loopDone, tool, events, ran, recorded, steerVars>>

UserStops ==
    /\ phase \in {"running", "paused", "stopping", "finalizing"}
    /\ ~stopRequested
    /\ stopRequested' = TRUE
    /\ phase' = IF phase = "finalizing" THEN "finalizing" ELSE "stopping"
    /\ cancelled' = TRUE
    /\ UNCHANGED <<proposed, outcome, pauseIntent, loopExists, pauseRequested, loopDone, tool, mailbox, events, ran, recorded, steerVars>>

BeginFinalization ==
    /\ loopDone /\ events = <<>>
    /\ phase \in {"running", "paused", "stopping"}
    /\ phase' = "finalizing"
    /\ proposed' = IF cancelled THEN "stopped" ELSE "completed"
    /\ UNCHANGED <<stopRequested, outcome, pauseIntent, loopExists, pauseRequested, cancelled, loopDone, tool, mailbox, events, ran, recorded, steerVars>>

CommitFinalization ==
    /\ phase = "finalizing"
    /\ phase' = "committed"
    /\ outcome' = IF stopRequested THEN "stopped" ELSE proposed
    /\ UNCHANGED <<stopRequested, proposed, pauseIntent, loopExists, pauseRequested, cancelled, loopDone, tool, mailbox, events, ran, recorded, steerVars>>

Report ==
    /\ phase = "committed"
    /\ phase' = "reported"
    /\ UNCHANGED <<stopRequested, proposed, outcome, pauseIntent, loopExists, pauseRequested, cancelled, loopDone, tool, mailbox, events, ran, recorded, steerVars>>

Done ==
    /\ phase = "reported"
    /\ UNCHANGED vars

Next ==
    \/ CoordinatorCreatesLoop
    \/ TurnCancelledBeforeLoop
    \/ LoopReceivesMessage
    \/ LoopModelReturns
    \/ LoopDropsSupersededCalls
    \/ UserSteers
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

NoToolFromBeforeASteer == ~staleStarted

MailboxBound == Len(mailbox) <= 2
=============================================================================
