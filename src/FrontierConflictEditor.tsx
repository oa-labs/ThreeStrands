import { useState } from "react";
import { isDefaultMeetingSummaryInstructions } from "./meetingSummaryInstructions";

export type FrontierCandidate = {
  operationId: string;
  deviceId: string;
  value: unknown;
};

export type FrontierConflict = {
  entityType: string;
  entityId: string;
  field: string;
  candidates: FrontierCandidate[];
};

/**
 * Presents the choices supplied by Replicated Sync. The selected operation
 * identifies the value to keep when resolving the field.
 */
export function FrontierConflictEditor({
  conflict,
  disabled,
  deviceName = (id) => `Device ${id.slice(0, 8)}`,
  onResolve,
}: {
  conflict: FrontierConflict;
  disabled: boolean;
  deviceName?(deviceId: string): string;
  onResolve(chosen: FrontierCandidate): void;
}) {
  const isMeetingSummary = conflict.entityType === "preferences" && conflict.entityId === "portable"
    && conflict.field === "meetingSummaryInstructions";
  const isClearableText = (conflict.entityType === "contact" && conflict.field === "location")
    || (conflict.entityType === "mail_account" && conflict.field === "displayName");
  // After a sync the same summary value can be represented by another device.
  const choiceKey = (candidate: FrontierCandidate) => isMeetingSummary ? JSON.stringify(candidate.value) : candidate.operationId;
  const first = conflict.candidates[0];
  const [selectedKey, setSelectedKey] = useState(() => first && choiceKey(first));
  const selected = conflict.candidates.find((candidate) => choiceKey(candidate) === selectedKey);
  return (
    <div className="notice accounts-config-notice frontier-conflict-editor">
      <strong>{conflict.entityType.replaceAll("_", " ")} conflict: {conflict.field}</strong>
      <fieldset className="settings-field">
        <legend>{conflict.candidates.length} concurrent {conflict.candidates.length === 1 ? "value" : "values"}</legend>
        {conflict.candidates.map((candidate) => (
          <label key={candidate.operationId}>
            <input
              type="radio"
              name={`${conflict.entityId}-${conflict.field}`}
              checked={selected === candidate}
              onChange={() => setSelectedKey(choiceKey(candidate))}
            />
            <span>{deviceName(candidate.deviceId)}: {isMeetingSummary && isDefaultMeetingSummaryInstructions(candidate.value)
              ? "Use default instructions"
              : isClearableText && candidate.value === "" ? "Cleared by user" : JSON.stringify(candidate.value)}</span>
          </label>
        ))}
      </fieldset>
      <button type="button" className="btn btn-primary" disabled={disabled || !selected} onClick={() => selected && onResolve(selected)}>
        Resolve conflict
      </button>
    </div>
  );
}
