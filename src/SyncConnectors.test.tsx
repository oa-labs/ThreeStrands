import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("./replicatedSync");

import * as sync from "./replicatedSync";
import { useSettingsOperation } from "./settingsOperations";
import {
  applyS3Preset,
  ConnectorCard,
  connectorDisplayName,
  connectorKindLabel,
  ConnectorList,
  EMPTY_S3_FORM,
  s3ConfigFromForm,
  s3FormComplete,
  s3PermissionsPolicy,
  s3SpaceLine,
  s3TestChecklist,
  s3TestPassed,
} from "./SyncConnectors";
import type { Operation } from "./syncSettingsParts";

const refresh = vi.fn(async () => {});

function Harness({ children }: { children: (operation: Operation) => ReactNode }) {
  const operation = useSettingsOperation(refresh);
  return <>{children(operation)}</>;
}

const passing: sync.S3ConnectionTest = {
  reachable: true,
  canList: true,
  canWrite: true,
  canRead: true,
  canDelete: true,
  versioningEnabled: false,
  error: null,
  spacePresence: "none",
};

const s3Status: sync.ReplicatedSyncTransportStatus = {
  instanceId: "s3-1",
  kind: "s3",
  label: null,
  location: "https://s3.example.com · sync-bucket/team",
  supportsDeleteData: true,
  s3Config: { endpoint: "https://s3.example.com", region: "auto", bucket: "sync-bucket", prefix: "team", pathStyle: false, label: null },
  health: "healthy",
  headDiscovery: true,
  pending: 0,
  delivered: 0,
  failed: 0,
};

beforeEach(() => {
  vi.clearAllMocks();
  Object.defineProperty(navigator, "clipboard", { value: { writeText: vi.fn(async () => {}) }, configurable: true });
});
afterEach(cleanup);

describe("connector naming", () => {
  it("labels each kind and prefers a connector's name over its location", () => {
    expect(["folder", "s3"].map(connectorKindLabel)).toEqual(["Shared folder", "S3 storage"]);
    expect(connectorDisplayName({ label: "Team bucket", location: "x" })).toBe("Team bucket");
    expect(connectorDisplayName({ label: "  ", location: "x" })).toBe("x");
    expect(connectorDisplayName({ label: null, location: "x" })).toBe("x");
  });
});

describe("the S3 form model", () => {
  it("fills endpoint, region, and path style from a preset without touching the rest", () => {
    const form = applyS3Preset({ ...EMPTY_S3_FORM, bucket: "b-1", accessKeyId: "AKIA" }, "minio");
    expect(form).toMatchObject({ preset: "minio", endpoint: "http://127.0.0.1:9000", region: "us-east-1", pathStyle: true, bucket: "b-1", accessKeyId: "AKIA" });
    expect(applyS3Preset(form, "r2")).toMatchObject({ region: "auto", pathStyle: false });
    expect(applyS3Preset(form, "").preset).toBe("");
  });

  it("needs endpoint, region, bucket, and both key parts before testing", () => {
    const complete = { ...EMPTY_S3_FORM, endpoint: "https://s3.example.com", region: "auto", bucket: "b", accessKeyId: "a", secretAccessKey: "s" };
    expect(s3FormComplete(complete)).toBe(true);
    for (const field of ["endpoint", "region", "bucket", "accessKeyId", "secretAccessKey"] as const) {
      expect(s3FormComplete({ ...complete, [field]: "  " })).toBe(false);
    }
    expect(s3ConfigFromForm({ ...complete, prefix: " /team/sync/ ", label: " " })).toEqual({
      endpoint: "https://s3.example.com",
      region: "auto",
      bucket: "b",
      prefix: "team/sync",
      pathStyle: false,
      label: null,
    });
  });

  it("builds a minimal policy scoped to the bucket and folder", () => {
    const scoped = JSON.parse(s3PermissionsPolicy("sync-bucket", "/team/"));
    expect(scoped.Statement[0]).toEqual({
      Effect: "Allow",
      Action: ["s3:ListBucket"],
      Resource: "arn:aws:s3:::sync-bucket",
      Condition: { StringLike: { "s3:prefix": ["team/*"] } },
    });
    expect(scoped.Statement[1].Resource).toBe("arn:aws:s3:::sync-bucket/team/*");
    expect(scoped.Statement[1].Action).toEqual(["s3:GetObject", "s3:PutObject", "s3:DeleteObject"]);
    expect(JSON.parse(s3PermissionsPolicy("", "")).Statement[1].Resource).toBe("arn:aws:s3:::YOUR-BUCKET/*");
  });

  it("summarizes a connection test", () => {
    expect(s3TestPassed(passing)).toBe(true);
    expect(s3TestPassed({ ...passing, canDelete: false })).toBe(false);
    expect(s3TestChecklist({ ...passing, canWrite: false }).find((line) => line.label === "Can write")?.ok).toBe(false);
    expect(s3SpaceLine({ ...passing, spacePresence: "existing" })).toMatch(/Existing sync group/);
    expect(s3SpaceLine({ ...passing, spacePresence: "none" })).toMatch(/ready for a new sync group/);
    expect(s3SpaceLine({ ...passing, spacePresence: "legacy" })).toMatch(/earlier test version/);
    expect(s3SpaceLine({ ...passing, spacePresence: null })).toBeNull();
  });
});

async function openS3Form() {
  render(<Harness>{(operation) => <ConnectorList transports={[]} operation={operation} refresh={refresh} />}</Harness>);
  fireEvent.click(screen.getByRole("button", { name: /^S3 storage/ }));
  return screen.getByRole("group", { name: "Add S3 storage" });
}

function fillS3(form: HTMLElement) {
  const set = (name: string, value: string) => fireEvent.change(within(form).getByLabelText(name), { target: { value } });
  set("Endpoint URL", "https://s3.example.com");
  set("Region", "auto");
  set("Bucket", "sync-bucket");
  set("Folder in the Bucket (Optional)", "team");
  set("Access Key ID", "AKIAEXAMPLE");
  set("Secret Access Key", "s3-secret");
}

describe("adding an S3 connector", () => {
  it("keeps the secret in a password field and requires a passing test before adding", async () => {
    vi.mocked(sync.replicatedSyncProbeS3).mockResolvedValue(passing);
    vi.mocked(sync.replicatedSyncAddS3).mockResolvedValue(null);
    const form = await openS3Form();
    expect(within(form).getByLabelText("Secret Access Key")).toHaveAttribute("type", "password");
    const test = within(form).getByRole("button", { name: "Test Connection" });
    const add = within(form).getByRole("button", { name: "Add connector" });
    expect(test).toBeDisabled();
    expect(add).toBeDisabled();

    fillS3(form);
    expect(add).toBeDisabled();
    fireEvent.click(test);
    await waitFor(() => expect(add).toBeEnabled());
    expect(sync.replicatedSyncProbeS3).toHaveBeenCalledWith(
      { endpoint: "https://s3.example.com", region: "auto", bucket: "sync-bucket", prefix: "team", pathStyle: false, label: null },
      { accessKeyId: "AKIAEXAMPLE", secretAccessKey: "s3-secret", sessionToken: null },
    );
    expect(within(form).getByText("Empty — ready for a new sync group.")).toBeInTheDocument();

    // Editing any field throws the result away.
    fireEvent.change(within(form).getByLabelText("Bucket"), { target: { value: "other-bucket" } });
    expect(add).toBeDisabled();
    expect(within(form).queryByRole("list", { name: "Connection test results" })).not.toBeInTheDocument();

    fireEvent.click(test);
    await waitFor(() => expect(add).toBeEnabled());
    fireEvent.click(add);
    await waitFor(() => expect(sync.replicatedSyncAddS3).toHaveBeenCalledTimes(1));
    expect(vi.mocked(sync.replicatedSyncAddS3).mock.calls[0]![0].bucket).toBe("other-bucket");
    await waitFor(() => expect(refresh).toHaveBeenCalled());
  });

  it("explains a failed check and a versioned bucket, and keeps Add disabled", async () => {
    vi.mocked(sync.replicatedSyncProbeS3).mockResolvedValue({
      ...passing,
      canDelete: false,
      versioningEnabled: true,
      error: "transport authentication failed: AccessDenied: denied",
    });
    const form = await openS3Form();
    fillS3(form);
    fireEvent.click(within(form).getByRole("button", { name: "Test Connection" }));

    const results = await within(form).findByRole("list", { name: "Connection test results" });
    expect(within(results).getByText(/Can delete/).closest("li")).toHaveClass("sync-probe-failed");
    expect(within(results).getByText(/Can write/).closest("li")).toHaveClass("sync-probe-ok");
    expect(within(form).getByText(/AccessDenied/)).toBeInTheDocument();
    expect(within(form).getByText(/keeps old versions of files/)).toBeInTheDocument();
    expect(within(form).getByRole("button", { name: "Add connector" })).toBeDisabled();
  });

  it("offers presets and a copyable permissions policy", async () => {
    const form = await openS3Form();
    fireEvent.change(within(form).getByLabelText("Provider"), { target: { value: "r2" } });
    expect(within(form).getByLabelText("Region")).toHaveValue("auto");
    expect(within(form).getByText(/Replace ACCOUNT_ID/)).toBeInTheDocument();
    fireEvent.change(within(form).getByLabelText("Bucket"), { target: { value: "sync-bucket" } });
    expect(within(form).getByLabelText("Minimal access policy")).toHaveTextContent("arn:aws:s3:::sync-bucket");
    fireEvent.click(within(form).getByRole("button", { name: "Copy policy" }));
    expect(navigator.clipboard.writeText).toHaveBeenCalledWith(expect.stringContaining("s3:ListBucket"));
  });
});

describe("connector cards", () => {
  function renderCard(transport: sync.ReplicatedSyncTransportStatus) {
    render(<Harness>{(operation) => <ul><ConnectorCard transport={transport} operation={operation} refresh={refresh} /></ul>}</Harness>);
    return screen.getByRole("listitem");
  }

  it("leads with the S3 bucket name when the connector is unnamed", () => {
    const card = renderCard(s3Status);
    expect(within(card).getByText("sync-bucket", { selector: "strong" })).toBeInTheDocument();
    expect(within(card).getByText(s3Status.location)).toBeInTheDocument();
    expect(within(card).getByText("S3 storage")).toBeInTheDocument();
    cleanup();
    const named = renderCard({ ...s3Status, label: "Team bucket" });
    expect(within(named).getByText("Team bucket", { selector: "strong" })).toBeInTheDocument();
    expect(within(named).getByText(s3Status.location)).toBeInTheDocument();
  });

  it("renames a connector", async () => {
    vi.mocked(sync.replicatedSyncUpdateConnector).mockResolvedValue(null);
    const card = renderCard(s3Status);
    fireEvent.click(within(card).getByRole("button", { name: "Edit…" }));
    const name = within(card).getByLabelText("Name");
    expect(name).toHaveAttribute("maxLength", "60");
    fireEvent.change(name, { target: { value: "Team bucket" } });
    fireEvent.click(within(card).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sync.replicatedSyncUpdateConnector).toHaveBeenCalledWith("s3-1", { label: "Team bucket" }));
  });

  it("tests replacement S3 credentials against the same bucket before saving them", async () => {
    vi.mocked(sync.replicatedSyncProbeS3).mockResolvedValue(passing);
    vi.mocked(sync.replicatedSyncUpdateConnector).mockResolvedValue(null);
    const card = renderCard(s3Status);
    fireEvent.click(within(card).getByRole("button", { name: "Edit…" }));
    fireEvent.click(within(card).getByRole("button", { name: "Replace credentials…" }));
    const panel = within(card).getByRole("group", { name: "Replace credentials" });
    const save = within(panel).getByRole("button", { name: "Test and save" });
    expect(save).toBeDisabled();
    fireEvent.change(within(panel).getByLabelText("Access Key ID"), { target: { value: "AKIANEW" } });
    fireEvent.change(within(panel).getByLabelText("Secret Access Key"), { target: { value: "new-secret" } });
    fireEvent.click(save);

    await waitFor(() => expect(sync.replicatedSyncUpdateConnector).toHaveBeenCalledWith("s3-1", {
      credentials: { kind: "s3", accessKeyId: "AKIANEW", secretAccessKey: "new-secret", sessionToken: null },
    }));
    expect(sync.replicatedSyncProbeS3).toHaveBeenCalledWith(s3Status.s3Config, { accessKeyId: "AKIANEW", secretAccessKey: "new-secret", sessionToken: null });
  });

  it("keeps the old credentials when the new ones fail the test", async () => {
    vi.mocked(sync.replicatedSyncProbeS3).mockResolvedValue({ ...passing, canList: false, canWrite: false, canRead: false, canDelete: false, error: "SignatureDoesNotMatch" });
    const card = renderCard(s3Status);
    fireEvent.click(within(card).getByRole("button", { name: "Edit…" }));
    fireEvent.click(within(card).getByRole("button", { name: "Replace credentials…" }));
    const panel = within(card).getByRole("group", { name: "Replace credentials" });
    fireEvent.change(within(panel).getByLabelText("Access Key ID"), { target: { value: "AKIANEW" } });
    fireEvent.change(within(panel).getByLabelText("Secret Access Key"), { target: { value: "wrong" } });
    fireEvent.click(within(panel).getByRole("button", { name: "Test and save" }));

    expect(await within(card).findByText("SignatureDoesNotMatch")).toBeInTheDocument();
    expect(sync.replicatedSyncUpdateConnector).not.toHaveBeenCalled();
  });

  it("offers credential replacement for S3 but not for folders", () => {
    const s3 = renderCard(s3Status);
    fireEvent.click(within(s3).getByRole("button", { name: "Edit…" }));
    expect(within(s3).getByRole("button", { name: "Replace credentials…" })).toBeInTheDocument();
    cleanup();
    const folder = renderCard({ ...s3Status, kind: "folder", location: "/Users/me/Sync", s3Config: null });
    fireEvent.click(within(folder).getByRole("button", { name: "Edit…" }));
    expect(within(folder).queryByRole("button", { name: "Replace credentials…" })).not.toBeInTheDocument();
  });

  it("lets users back out of S3 deletion and disconnect without deleting files", async () => {
    vi.mocked(sync.replicatedSyncRemoveTransport).mockResolvedValueOnce(undefined);
    const card = within(renderCard(s3Status));
    fireEvent.click(card.getByRole("button", { name: "Disconnect…" }));
    let confirm = within(card.getByRole("group", { name: "Disconnect connector confirmation" }));
    expect(card.queryByRole("button", { name: "Disconnect…" })).not.toBeInTheDocument();
    expect(confirm.getByRole("button", { name: "Cancel" })).toHaveFocus();
    expect(confirm.getByText(/encrypted sync files will stay there/)).toBeInTheDocument();
    fireEvent.click(confirm.getByRole("button", { name: "Delete files first…" }));
    const remove = within(card.getByRole("group", { name: "Delete sync files confirmation" }));
    const back = remove.getByRole("button", { name: "Back" });
    expect(back).toHaveFocus();
    expect(remove.getByText(/lifecycle rules remove them/)).toBeInTheDocument();
    expect(sync.replicatedSyncRemoveTransport).not.toHaveBeenCalled();

    fireEvent.click(back);
    confirm = within(card.getByRole("group", { name: "Disconnect connector confirmation" }));
    fireEvent.click(confirm.getByRole("button", { name: "Cancel" }));
    const trigger = card.getByRole("button", { name: "Disconnect…" });
    expect(trigger).toHaveFocus();
    fireEvent.click(trigger);
    fireEvent.click(card.getByRole("button", { name: "Disconnect and keep files" }));
    await waitFor(() => expect(refresh).toHaveBeenCalled());
    expect(sync.replicatedSyncRemoveTransport).toHaveBeenCalledExactlyOnceWith("s3-1", false);
  });

  it("shows a deletion failure on the connector and lets users try again", async () => {
    vi.mocked(sync.replicatedSyncRemoveTransport).mockRejectedValueOnce(new Error("Access denied"));
    const card = within(renderCard(s3Status));
    fireEvent.click(card.getByRole("button", { name: "Disconnect…" }));
    fireEvent.click(card.getByRole("button", { name: "Delete files first…" }));
    fireEvent.click(card.getByRole("button", { name: "Delete remote files and disconnect" }));

    expect(await card.findByRole("alert")).toHaveTextContent("Couldn’t finish deleting files and disconnecting. Access denied");
    expect(card.queryByText("Deleting files and disconnecting…")).not.toBeInTheDocument();
    expect(card.getByRole("button", { name: "Disconnect…" })).toBeEnabled();
    expect(refresh).not.toHaveBeenCalled();
  });
});

describe("adding another connector", () => {
  it("keeps Cancel in the setup panel on both steps and returns to the connector list", () => {
    render(<Harness>{(operation) => <ConnectorList transports={[s3Status]} operation={operation} refresh={refresh} />}</Harness>);
    expect(screen.queryByRole("group", { name: "Connector type" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Add another connector" }));
    const panel = within(screen.getByRole("group", { name: "Add another connector" }));
    expect(panel.getByText(/keeps your devices syncing if one provider is down/)).toBeInTheDocument();
    const cancel = panel.getByRole("button", { name: "Cancel" });
    const folderChoice = () => within(panel.getByRole("group", { name: "Connector type" })).getByRole("button", { name: /^Shared folder/ });

    fireEvent.click(folderChoice());
    expect(panel.getByRole("group", { name: "Add Shared folder" })).toBeInTheDocument();
    expect(panel.getByRole("button", { name: "Cancel" })).toBe(cancel);
    fireEvent.click(panel.getByRole("button", { name: /Back/ }));
    fireEvent.click(folderChoice());
    fireEvent.click(cancel);

    expect(screen.queryByRole("group", { name: "Add another connector" })).not.toBeInTheDocument();
    expect(screen.getByRole("list", { name: "Connectors" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Add another connector" }));
    const reopenedPanel = within(screen.getByRole("group", { name: "Add another connector" }));
    expect(reopenedPanel.getByRole("group", { name: "Connector type" })).toBeInTheDocument();
    fireEvent.click(reopenedPanel.getByRole("button", { name: "Cancel" }));
    expect(screen.getByRole("button", { name: "Add another connector" })).toBeInTheDocument();
  });
});
