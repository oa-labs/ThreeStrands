import { logBackgroundFailure } from "./errors";
import { openDocs } from "./helpDocs";
import { Circle, CircleCheck } from "lucide-react";
import { useCallback, useEffect, useId, useRef, useState } from "react";
import {
  completeSteps,
  coreComplete,
  coreStepsFor,
  optionalStepsFor,
  readGettingStarted,
  remainingCoreSteps,
  satisfiedFactSteps,
  saveGettingStarted,
  showGettingStarted,
  type GettingStartedFacts,
  type GettingStartedState,
  type GettingStartedStepId,
} from "./gettingStartedSteps";
import { ContextSectionHeader } from "./ContextSections";
import { ICON_SIZE } from "./iconSizes";

export function useGettingStarted({ mailConnected, calendarConnected, aiReady, calendarOnly = false }: GettingStartedFacts & { calendarOnly?: boolean }) {
  const [state, setState] = useState<GettingStartedState>(readGettingStarted);
  const coreDone = coreComplete(state, calendarOnly);
  const prevCoreDone = useRef(coreDone);
  const [justCompletedCore, setJustCompletedCore] = useState(false);

  const update = useCallback((change: (current: GettingStartedState) => GettingStartedState) => {
    setState((current) => {
      const next = change(current);
      if (next !== current) saveGettingStarted(next);
      return next;
    });
  }, []);

  useEffect(() => {
    update((current) => completeSteps(current, satisfiedFactSteps({ mailConnected, calendarConnected, aiReady })));
  }, [mailConnected, calendarConnected, aiReady, update]);

  useEffect(() => {
    if (!prevCoreDone.current && coreDone) {
      setJustCompletedCore(true);
    }
    prevCoreDone.current = coreDone;
  }, [coreDone]);

  const complete = useCallback((id: GettingStartedStepId) => update((current) => completeSteps(current, [id])), [update]);
  const dismiss = useCallback(() => {
    setJustCompletedCore(false);
    update((current) => (current.dismissed ? current : { ...current, dismissed: true }));
  }, [update]);

  const visible = showGettingStarted(state, calendarOnly);
  const showPanel = visible || justCompletedCore;

  return {
    state,
    visible,
    showPanel,
    coreDone,
    justCompletedCore,
    remaining: remainingCoreSteps(state, calendarOnly).length,
    complete,
    dismiss,
  };
}

export function GettingStartedPanel({
  state,
  coreDone,
  onAction,
  collapsed = false,
  onToggle,
  onDismiss,
  canArchive = true,
  calendarOnly = false,
}: {
  state: GettingStartedState;
  coreDone: boolean;
  onAction(id: GettingStartedStepId): void;
  collapsed?: boolean;
  onToggle(): void;
  onDismiss(): void;
  canArchive?: boolean;
  calendarOnly?: boolean;
}) {
  const bodyId = useId();
  const [expandedOverride, setExpandedOverride] = useState<GettingStartedStepId | null>(null);
  const coreSteps = coreStepsFor(calendarOnly);
  const optionalSteps = optionalStepsFor(calendarOnly);
  const firstOpenCore = coreSteps.find((step) => !state.completed.includes(step.id))?.id ?? null;
  const activeStepId = expandedOverride && !state.completed.includes(expandedOverride)
    ? expandedOverride
    : firstOpenCore;
  const doneCoreCount = coreSteps.filter((step) => state.completed.includes(step.id)).length;
  const header = (
    <ContextSectionHeader
      title={coreDone ? "You’re All Set" : "Getting Started"}
      toggle={{ collapsed, controls: bodyId, onToggle }}
      actions={coreDone ? undefined : (
        <span className="context-count getting-started-count">{doneCoreCount} of {coreSteps.length}</span>
      )}
    />
  );

  if (coreDone) {
    const openOptional = optionalSteps.filter((step) => !state.completed.includes(step.id));
    return (
      <section className="getting-started-panel" aria-label="Getting Started">
        {header}
        <div id={bodyId} className="getting-started-body" hidden={collapsed}>
          <p className="getting-started-intro">You’ve got the basics down.</p>
          {openOptional.length > 0 ? (
            <div className="getting-started-optional-group">
              <h4>When You’re Ready</h4>
              <ul className="getting-started-optional-list">
                {openOptional.map((step) => (
                  <li key={step.id} aria-label={step.title}>
                    <Circle size={ICON_SIZE.sm} aria-hidden="true" />
                    <span className="getting-started-optional-title">{step.title}</span>
                    <button type="button" className="btn-link" onClick={() => onAction(step.id)}>
                      {step.actionLabel}
                    </button>
                  </li>
                ))}
              </ul>
            </div>
          ) : null}
          <div className="getting-started-actions">
            <button type="button" className="btn-link" onClick={() => { openDocs("index").catch(logBackgroundFailure("Opening help")); }}>
              Read the Docs
            </button>
            <button type="button" className="btn btn-primary btn-sm" onClick={onDismiss}>Done</button>
          </div>
        </div>
      </section>
    );
  }

  return (
    <section className="getting-started-panel" aria-label="Getting Started">
      {header}
      <div id={bodyId} className="getting-started-body" hidden={collapsed}>
        <div className="getting-started-progress">
          <progress value={doneCoreCount} max={coreSteps.length} aria-label="Getting Started progress" />
        </div>
        <ol className="getting-started-steps">
          {coreSteps.map((step) => {
            const done = state.completed.includes(step.id);
            const expanded = !done && step.id === activeStepId;
            const archiveBlocked = step.id === "archive" && !canArchive;
            return (
              <li key={step.id} className={done ? "done" : expanded ? "active" : undefined} aria-label={`${step.title}${done ? ", done" : ""}`}>
                {done ? (
                  <div className="getting-started-step-row">
                    <CircleCheck size={ICON_SIZE.md} aria-hidden="true" />
                    <span className="getting-started-step-title">{step.title}</span>
                  </div>
                ) : expanded ? (
                  <div className="getting-started-step-expanded">
                    <Circle size={ICON_SIZE.md} aria-hidden="true" />
                    <div className="getting-started-step">
                      <strong>{step.title}</strong>
                      <p>{archiveBlocked ? "Waiting for your first conversation…" : step.description}</p>
                      <div className="getting-started-step-actions">
                        <button type="button" className="btn btn-primary btn-sm" disabled={archiveBlocked} onClick={() => onAction(step.id)}>
                          {step.actionLabel}
                        </button>
                        <button type="button" className="btn-link" onClick={() => { openDocs(step.docSlug, step.docSection).catch(logBackgroundFailure("Opening help")); }}>
                          Learn More<span className="sr-only">: {step.title}</span>
                        </button>
                      </div>
                    </div>
                  </div>
                ) : (
                  <button type="button" className="getting-started-step-toggle" onClick={() => setExpandedOverride(step.id)}>
                    <Circle size={ICON_SIZE.md} aria-hidden="true" />
                    <span className="getting-started-step-title">{step.title}</span>
                  </button>
                )}
              </li>
            );
          })}
        </ol>
        <div className="getting-started-optional-group">
          <h4>Optional</h4>
          <ul className="getting-started-optional-list">
            {optionalSteps.map((step) => {
              const done = state.completed.includes(step.id);
              return (
                <li key={step.id} className={done ? "done" : undefined} aria-label={`${step.title}${done ? ", done" : ""}`}>
                  {done ? <CircleCheck size={ICON_SIZE.sm} aria-hidden="true" /> : <Circle size={ICON_SIZE.sm} aria-hidden="true" />}
                  <span className="getting-started-optional-title">{step.title}</span>
                  {done ? null : (
                    <button type="button" className="btn-link" onClick={() => onAction(step.id)}>
                      {step.actionLabel}
                    </button>
                  )}
                  <button type="button" className="btn-link getting-started-optional-docs" onClick={() => { openDocs(step.docSlug, step.docSection).catch(logBackgroundFailure("Opening help")); }}>
                    Learn More<span className="sr-only">: {step.title}</span>
                  </button>
                </li>
              );
            })}
          </ul>
        </div>
        <div className="getting-started-actions">
          <button type="button" className="btn-link" onClick={() => { openDocs("index").catch(logBackgroundFailure("Opening help")); }}>
            Read the Docs
          </button>
          <button type="button" className="btn btn-ghost btn-sm" onClick={onDismiss}>
            Hide Getting Started
          </button>
        </div>
      </div>
    </section>
  );
}
