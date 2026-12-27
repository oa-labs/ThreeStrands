import { useState } from "react";
import {
  formatConflictHeading,
  formatConflictValue,
} from "./frontierConflictDisplay";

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
  entityLabel,
  deviceName = (id) => `Device ${id.slice(0, 8)}`,
  deviceInfo,
  onResolve,
}: {
  conflict: FrontierConflict;
  disabled: boolean;
  entityLabel?: string | null;
  deviceName?(deviceId: string): string;
  deviceInfo?(deviceId: string): { name: string; isSelf?: boolean };
  onResolve(chosen: FrontierCandidate): void;
}) {
  const isMeetingSummary = conflict.entityType === "preferences" && conflict.entityId === "portable"
    && conflict.field === "meetingSummaryInstructions";
  // After a sync the same summary value can be represented by another device.
  const choiceKey = (candidate: FrontierCandidate) => isMeetingSummary ? JSON.stringify(candidate.value) : candidate.operationId;
  const [selectedKey, setSelectedKey] = useState<string | null>(() => (
    conflict.candidates.length === 1 ? choiceKey(conflict.candidates[0]!) : null
  ));
  const selected = selectedKey === null
    ? undefined
    : conflict.candidates.find((candidate) => choiceKey(candidate) === selectedKey);
  const { title, subtitle } = formatConflictHeading(conflict, entityLabel);
  const resolveDeviceInfo = (deviceId: string) => deviceInfo
    ? deviceInfo(deviceId)
    : { name: deviceName(deviceId), isSelf: false };
  const versionWord = conflict.candidates.length === 1 ? "version" : "versions";

  return (
    <div className="frontier-conflict-editor">
      <div className="sync-conflict-header">
        <h4 className="sync-conflict-title">{title}</h4>
        {subtitle ? <span className="sync-conflict-field">{subtitle}</span> : null}
      </div>
      <fieldset className="sync-conflict-choices">
        <legend className="sync-conflict-legend">
          Choose a value to keep ({conflict.candidates.length} {versionWord})
        </legend>
        {conflict.candidates.map((candidate) => {
          const isSelected = selected === candidate;
          const formatted = formatConflictValue(conflict, candidate.value);
          const info = resolveDeviceInfo(candidate.deviceId);
          return (
            <label
              key={candidate.operationId}
              className={isSelected ? "sync-conflict-option is-selected" : "sync-conflict-option"}
            >
              <input
                type="radio"
                name={`${conflict.entityType}-${conflict.entityId}-${conflict.field}`}
                checked={isSelected}
                onChange={() => setSelectedKey(choiceKey(candidate))}
              />
              <span className="sync-conflict-option-body">
                <span className={formatted.mono ? "sync-conflict-value sync-conflict-value-mono" : "sync-conflict-value"}>
                  {formatted.text}
                </span>{" "}
                <span className="sync-conflict-meta">
                  {info.name}{info.isSelf ? " · This device" : ""}
                </span>
              </span>
            </label>
          );
        })}
      </fieldset>
      <div className="sync-conflict-actions">
        <button
          type="button"
          className="btn"
          disabled={disabled || !selected}
          onClick={() => selected && onResolve(selected)}
        >
          Keep Selected
        </button>
      </div>
    </div>
  );
}
