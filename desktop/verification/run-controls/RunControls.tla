------------------------------ MODULE RunControls ------------------------------
EXTENDS Naturals, Sequences

CONSTANT MaxActions

VARIABLES
    path,
    presented,
    phase,
    stopRequested,
    proposed,
    outcome,
    pauseIntent,
    stopIntent,
    attached,
    runStarted,
    planned,
    started,
    targetPause,
    targetCancel,
    pending,
    runDone,
    events,
    ran,
    recorded,
    admitted,
    admittedWhilePaused

vars == <<path, presented, phase, stopRequested, proposed, outcome, pauseIntent, stopIntent, attached, runStarted,
          planned, started, targetPause, targetCancel, pending, runDone, events, ran, recorded,
          admitted, admittedWhilePaused>>

ControlsLive == path = "agent" \/ planned

Init ==
    /\ path \in {"agent", "routine"}
    /\ presented = (path = "routine")
    /\ phase = "starting"
    /\ stopRequested = FALSE
    /\ proposed = "none"
    /\ outcome = "none"
    /\ pauseIntent = FALSE
    /\ stopIntent = FALSE
    /\ attached = FALSE
    /\ runStarted = FALSE
    /\ planned = FALSE
    /\ started = FALSE
    /\ targetPause = FALSE
    /\ targetCancel = FALSE
    /\ pending = "none"
    /\ runDone = FALSE
    /\ events = <<>>
    /\ ran = 0
    /\ recorded = 0
    /\ admitted = 0
    /\ admittedWhilePaused = FALSE

AgentRunPresented ==
    /\ path = "agent" /\ ~presented
    /\ presented' = TRUE
    /\ phase' = "running"
    /\ UNCHANGED <<path, stopRequested, proposed, outcome, pauseIntent, stopIntent, attached, runStarted, planned,
                   started, targetPause, targetCancel, pending, runDone, events, ran, recorded, admitted, admittedWhilePaused>>

AttachAgentLoop ==
    /\ path = "agent" /\ presented /\ ~attached
    /\ attached' = TRUE
    /\ runStarted' = TRUE
    /\ started' = TRUE
    /\ targetPause' = pauseIntent
    /\ targetCancel' = stopIntent
    /\ UNCHANGED <<path, presented, phase, stopRequested, proposed, outcome, pauseIntent, stopIntent, planned, pending,
                   runDone, events, ran, recorded, admitted, admittedWhilePaused>>

AttachSupervisor ==
    /\ path = "routine" /\ ~attached
    /\ attached' = TRUE
    /\ targetPause' = pauseIntent
    /\ targetCancel' = stopIntent
    /\ UNCHANGED <<path, presented, phase, stopRequested, proposed, outcome, pauseIntent, stopIntent, runStarted, planned,
                   started, pending, runDone, events, ran, recorded, admitted, admittedWhilePaused>>

SupervisorRunResets ==
    /\ path = "routine" /\ attached /\ ~runStarted
    /\ runStarted' = TRUE
    /\ targetPause' = FALSE
    /\ targetCancel' = FALSE
    /\ UNCHANGED <<path, presented, phase, stopRequested, proposed, outcome, pauseIntent, stopIntent, attached, planned,
                   started, pending, runDone, events, ran, recorded, admitted, admittedWhilePaused>>

PlannedAppliesIntents ==
    /\ path = "routine" /\ runStarted /\ ~planned
    /\ planned' = TRUE
    /\ targetPause' = (pauseIntent \/ targetPause)
    /\ targetCancel' = (stopIntent \/ targetCancel)
    /\ UNCHANGED <<path, presented, phase, stopRequested, proposed, outcome, pauseIntent, stopIntent, attached, runStarted,
                   started, pending, runDone, events, ran, recorded, admitted, admittedWhilePaused>>

SupervisorStarts ==
    /\ path = "routine" /\ planned /\ ~started /\ ~targetCancel
    /\ started' = TRUE
    /\ phase' = IF phase = "starting" THEN (IF pauseIntent THEN "paused" ELSE "running") ELSE phase
    /\ UNCHANGED <<path, presented, stopRequested, proposed, outcome, pauseIntent, stopIntent, attached, runStarted, planned,
                   targetPause, targetCancel, pending, runDone, events, ran, recorded, admitted, admittedWhilePaused>>

AdmitAction ==
    /\ started /\ ~runDone /\ pending = "none" /\ admitted < MaxActions
    /\ ~targetPause /\ ~targetCancel
    /\ admitted' = admitted + 1
    /\ pending' = IF path = "agent" THEN "announced" ELSE "admitted"
    /\ events' = IF path = "agent" THEN Append(events, "started") ELSE events
    /\ admittedWhilePaused' = (admittedWhilePaused \/ pauseIntent)
    /\ UNCHANGED <<path, presented, phase, stopRequested, proposed, outcome, pauseIntent, stopIntent, attached, runStarted,
                   planned, started, targetPause, targetCancel, runDone, ran, recorded>>

AnnounceAction ==
    /\ path = "routine" /\ pending = "admitted"
    /\ pending' = "announced"
    /\ events' = Append(events, "started")
    /\ UNCHANGED <<path, presented, phase, stopRequested, proposed, outcome, pauseIntent, stopIntent, attached, runStarted,
                   planned, started, targetPause, targetCancel, runDone, ran, recorded, admitted, admittedWhilePaused>>

ActionRuns ==
    /\ pending = "announced"
    /\ pending' = "none"
    /\ ran' = ran + 1
    /\ events' = IF path = "agent" THEN Append(events, "finished") ELSE events
    /\ UNCHANGED <<path, presented, phase, stopRequested, proposed, outcome, pauseIntent, stopIntent, attached, runStarted,
                   planned, started, targetPause, targetCancel, runDone, recorded, admitted, admittedWhilePaused>>

ToolRefusedAtCard ==
    /\ path = "agent" /\ pending = "announced"
    /\ pending' = "none"
    /\ events' = Append(events, "refused")
    /\ UNCHANGED <<path, presented, phase, stopRequested, proposed, outcome, pauseIntent, stopIntent, attached, runStarted,
                   planned, started, targetPause, targetCancel, runDone, ran, recorded, admitted, admittedWhilePaused>>

RecordedEvent == IF path = "agent" THEN "finished" ELSE "started"

MainHandlesEvent ==
    /\ events /= <<>>
    /\ events' = Tail(events)
    /\ recorded' = recorded + IF Head(events) = RecordedEvent /\ phase \in {"running", "paused", "stopping"} THEN 1 ELSE 0
    /\ UNCHANGED <<path, presented, phase, stopRequested, proposed, outcome, pauseIntent, stopIntent, attached, runStarted,
                   planned, started, targetPause, targetCancel, pending, runDone, ran, admitted, admittedWhilePaused>>

RunEnds ==
    /\ ~runDone /\ pending = "none"
    /\ \/ targetCancel /\ (runStarted \/ path = "agent")
       \/ started /\ ~targetPause /\ (admitted = MaxActions \/ path = "agent")
    /\ runDone' = TRUE
    /\ UNCHANGED <<path, presented, phase, stopRequested, proposed, outcome, pauseIntent, stopIntent, attached, runStarted,
                   planned, started, targetPause, targetCancel, pending, events, ran, recorded, admitted, admittedWhilePaused>>

UserPauses ==
    /\ presented
    /\ phase \in {"starting", "running"}
    /\ phase' = IF phase = "running" THEN "paused" ELSE phase
    /\ pauseIntent' = TRUE
    /\ targetPause' = IF attached THEN TRUE ELSE targetPause
    /\ UNCHANGED <<path, presented, stopRequested, proposed, outcome, stopIntent, attached, runStarted, planned, started,
                   targetCancel, pending, runDone, events, ran, recorded, admitted, admittedWhilePaused>>

UserResumes ==
    /\ presented
    /\ phase \in {"starting", "paused"}
    /\ phase' = IF phase = "paused" THEN "running" ELSE phase
    /\ pauseIntent' = FALSE
    /\ targetPause' = IF attached THEN FALSE ELSE targetPause
    /\ UNCHANGED <<path, presented, stopRequested, proposed, outcome, stopIntent, attached, runStarted, planned, started,
                   targetCancel, pending, runDone, events, ran, recorded, admitted, admittedWhilePaused>>

UserStops ==
    /\ presented
    /\ phase \in {"starting", "running", "paused", "stopping", "finalizing"}
    /\ ~stopRequested
    /\ stopRequested' = TRUE
    /\ phase' = IF phase = "finalizing" THEN "finalizing" ELSE "stopping"
    /\ stopIntent' = TRUE
    /\ targetCancel' = IF attached THEN TRUE ELSE targetCancel
    /\ UNCHANGED <<path, presented, proposed, outcome, pauseIntent, attached, runStarted, planned, started, targetPause,
                   pending, runDone, events, ran, recorded, admitted, admittedWhilePaused>>

BeginFinalization ==
    /\ runDone /\ events = <<>>
    /\ phase \in {"starting", "running", "paused", "stopping"}
    /\ phase' = "finalizing"
    /\ proposed' = IF targetCancel THEN "stopped" ELSE "completed"
    /\ UNCHANGED <<path, presented, stopRequested, outcome, pauseIntent, stopIntent, attached, runStarted, planned, started,
                   targetPause, targetCancel, pending, runDone, events, ran, recorded, admitted, admittedWhilePaused>>

CommitFinalization ==
    /\ phase = "finalizing"
    /\ phase' = "committed"
    /\ outcome' = IF stopRequested THEN "stopped" ELSE proposed
    /\ UNCHANGED <<path, presented, stopRequested, proposed, pauseIntent, stopIntent, attached, runStarted, planned, started,
                   targetPause, targetCancel, pending, runDone, events, ran, recorded, admitted, admittedWhilePaused>>

Report ==
    /\ phase = "committed"
    /\ phase' = "reported"
    /\ UNCHANGED <<path, presented, stopRequested, proposed, outcome, pauseIntent, stopIntent, attached, runStarted, planned,
                   started, targetPause, targetCancel, pending, runDone, events, ran, recorded, admitted, admittedWhilePaused>>

Done ==
    /\ phase = "reported"
    /\ UNCHANGED vars

Next ==
    \/ AgentRunPresented
    \/ AttachAgentLoop
    \/ AttachSupervisor
    \/ SupervisorRunResets
    \/ PlannedAppliesIntents
    \/ SupervisorStarts
    \/ AdmitAction
    \/ AnnounceAction
    \/ ActionRuns
    \/ ToolRefusedAtCard
    \/ MainHandlesEvent
    \/ RunEnds
    \/ UserPauses
    \/ UserResumes
    \/ UserStops
    \/ BeginFinalization
    \/ CommitFinalization
    \/ Report
    \/ Done

Spec == Init /\ [][Next]_vars

PauseReachesLoop ==
    (pauseIntent /\ attached /\ ControlsLive) => targetPause

StopReachesRun ==
    (stopIntent /\ attached /\ ControlsLive) => targetCancel

NoAdmissionWhilePaused ==
    ~admittedWhilePaused

ReportCountsEveryAction ==
    phase = "reported" => recorded >= ran

NoPhantomStep ==
    phase = "reported" => recorded <= ran

StopIsHonest ==
    (phase = "reported" /\ stopRequested) => outcome = "stopped"

EventBound == Len(events) <= 3
=============================================================================
