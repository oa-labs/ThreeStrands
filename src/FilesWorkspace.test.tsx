import { installTestShortcuts } from "./test/commandContext";
import { runWorkspaceCommand, workspaceCommandAvailable } from "./workspaceCommands";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FilesWorkspace, type FilesWorkspaceSnapshot } from "./FilesWorkspace";
import { mailClient } from "./data/client";
import { clearFilePreviewCache } from "./FilePreview";
import type { WorkspaceFile } from "./domain";
import { formatNoteDate } from "./noteDates";

const report: WorkspaceFile = { accountId:"you@example.com", messageId:"files-report",threadId:"report-thread",subject:"Next quarter",sentAt:"2026-10-01T12:00:00Z",sender:"Alice <alice@example.com>",direction:"received",attachment:{id:"report",filename:"forecast.pdf",mimeType:"application/pdf",size:2048},starred:false,availability:"download" };
const invite: WorkspaceFile = {...report,messageId:"files-invite",threadId:"invite-thread",subject:"Invitation: Weekly sync @ Tue Oct 14, 2026 10am - 11am (EDT)",attachment:{id:"invite",filename:"invite.ics",mimeType:"text/calendar",size:900}};
const copy: WorkspaceFile = {...report,messageId:"files-copy",threadId:"copy-thread",attachment:{...report.attachment,id:"copy"}};
const noteFile: WorkspaceFile = { accountId:"",messageId:"",threadId:"",subject:"Floor plans",sentAt:"2026-10-02T12:00:00Z",sender:"",direction:"received",attachment:{id:"0123456789abcdef0123456789abcdef",filename:"kitchen.png",mimeType:"image/png",size:4096},starred:false,availability:"offline",note:{id:"note-1",title:"Floor plans",dailyDate:null} };
describe("Files workspace", () => {
  afterEach(() => { cleanup(); vi.restoreAllMocks(); localStorage.clear(); clearFilePreviewCache(); });
  it("searches, opens, saves, and stars the keyboard-selected file without claiming editing or modal keys", async () => {
    vi.spyOn(mailClient, "listFiles").mockResolvedValue({ files: [report, copy], total: 2 });
    const open = vi.spyOn(mailClient, "openAttachment").mockResolvedValue();
    const save = vi.spyOn(mailClient, "saveAttachment").mockResolvedValue();
    const star = vi.spyOn(mailClient, "setFileStar").mockResolvedValue();
    render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={vi.fn()} />);
    installTestShortcuts({ focusedPane: "files", focusSearch: () => runWorkspaceCommand("files.search") });
    const rows = within(screen.getByRole("list", { name: "File list" }));
    await waitFor(() => expect(rows.getAllByRole("listitem")).toHaveLength(2));
    fireEvent.keyDown(document.body, { key: "/" });
    const search = screen.getByRole("searchbox", { name: "Search Files" });
    await waitFor(() => expect(search).toHaveFocus());
    fireEvent.keyDown(search, { key: "o" });
    fireEvent.keyDown(search, { key: "s", metaKey: true, shiftKey: true });
    expect(open).not.toHaveBeenCalled();
    expect(save).not.toHaveBeenCalled();
    const first = rows.getAllByRole("button", { name: /^forecast\.pdf/ })[0];
    if (!first) throw new Error("expected a forecast.pdf row");
    first.focus();
    fireEvent.keyDown(first, { key: "j" });
    fireEvent.keyDown(document.activeElement!, { key: "o" });
    fireEvent.keyDown(document.activeElement!, { key: "S", ctrlKey: true, shiftKey: true });
    fireEvent.keyDown(document.activeElement!, { key: "s" });
    await waitFor(() => expect(star).toHaveBeenCalledWith(copy.accountId, copy.messageId, copy.attachment.id, true));
    expect(open).toHaveBeenCalledWith(copy.messageId, copy.attachment.id);
    expect(save).toHaveBeenCalledWith(copy.messageId, copy.attachment.id);
    const modal = document.createElement("div"); modal.dataset.shortcutScope = "modal"; document.body.append(modal);
    for (const extra of [{ repeat: true }, { isComposing: true }]) fireEvent.keyDown(document.body, { key: "o", ...extra });
    fireEvent.keyDown(modal, { key: "o" });
    expect(open).toHaveBeenCalledTimes(1);
    modal.remove();
  });
  describe("files in notes", () => {
    it("shows the panoramic backdrop in Files only when scope is all", () => {
      vi.spyOn(mailClient, "listFiles").mockResolvedValue({ files: [], total: 0 });
      localStorage.setItem("threestrands.today.backdrop", "all");
      const { container } = render(<FilesWorkspace accountId={null} accountIds={[report.accountId]} onOpenThread={vi.fn()} />);
      const header = container.querySelector(".files-header")!;
      expect(header.querySelector(".today-backdrop")).toHaveAttribute("data-scene", "files");
      expect(header.querySelector(".files-header-actions .segmented")).not.toBeNull();
    });

    it("are asked for under both all-accounts and single-account scopes", async () => {
      const list = vi.spyOn(mailClient, "listFiles").mockResolvedValue({ files: [], total: 0 });
      render(<FilesWorkspace accountId={null} accountIds={[report.accountId, "other@example.com"]} onOpenThread={vi.fn()} />);
      await waitFor(() => expect(list).toHaveBeenLastCalledWith(expect.objectContaining({ includeNotes: true })));
      fireEvent.click(screen.getByRole("button", { name: /^Filters/ }));
      fireEvent.change(screen.getByRole("combobox", { name: "Account" }), { target: { value: "other@example.com" } });
      await waitFor(() => expect(list).toHaveBeenLastCalledWith(expect.objectContaining({ accountIds: ["other@example.com"], includeNotes: true })));
      cleanup();
      list.mockClear();
      render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={vi.fn()} />);
      await waitFor(() => expect(list).toHaveBeenCalled());
      expect(list).toHaveBeenLastCalledWith(expect.objectContaining({ accountIds: [report.accountId], includeNotes: true }));
    });

    it("name their note, open it, and open, save, and star the file", async () => {
      vi.spyOn(mailClient, "listFiles").mockResolvedValue({ files: [noteFile, report], total: 2 });
      const open = vi.spyOn(mailClient, "openNoteAttachment").mockResolvedValue();
      const save = vi.spyOn(mailClient, "saveNoteAttachment").mockResolvedValue();
      const star = vi.spyOn(mailClient, "setNoteAttachmentStar").mockResolvedValue();
      const mailStar = vi.spyOn(mailClient, "setFileStar").mockResolvedValue();
      const onOpenNote = vi.fn();
      const onReportSpam = vi.fn();
      render(<FilesWorkspace accountId={null} accountIds={[report.accountId]} onOpenThread={vi.fn()} onOpenNote={onOpenNote} onReportSpam={onReportSpam} />);
      const rows = within(await screen.findByRole("list", { name: "File list" }));
      const row = await rows.findByRole("button", { name: /^kitchen\.png/ });
      expect(row).toHaveTextContent("Floor plans");
      const rail = within(screen.getByRole("complementary", { name: "File context" }));
      expect(rail.getByRole("heading", { name: "kitchen.png" })).toBeInTheDocument();
      expect(rail.queryByText("From")).not.toBeInTheDocument();
      expect(rail.queryByRole("button", { name: /Mark Spam/ })).not.toBeInTheDocument();
      fireEvent.click(rail.getByRole("button", { name: "Floor plans" }));
      expect(onOpenNote).toHaveBeenCalledWith("note-1");
      fireEvent.click(rail.getByRole("button", { name: /^Open/ }));
      fireEvent.click(rail.getByRole("button", { name: /Save as/ }));
      fireEvent.click(rail.getByRole("button", { name: "Star kitchen.png" }));
      await waitFor(() => expect(star).toHaveBeenCalledWith(noteFile.attachment.id, true));
      expect(open).toHaveBeenCalledWith(noteFile.attachment.id);
      expect(save).toHaveBeenCalledWith(noteFile.attachment.id);
      expect(mailStar).not.toHaveBeenCalled();
      fireEvent.doubleClick(row);
      expect(open).toHaveBeenCalledTimes(2);
    });

    it("say when another device's file hasn't arrived, and name a day by its date", async () => {
      const day: WorkspaceFile = { ...noteFile, availability: "syncing", note: { id: "daily:2026-10-02", title: "2026-10-02", dailyDate: "2026-10-02" } };
      vi.spyOn(mailClient, "listFiles").mockResolvedValue({ files: [day], total: 1 });
      const preview = vi.spyOn(mailClient, "noteAttachmentPreview");
      render(<FilesWorkspace accountId={null} accountIds={[report.accountId]} onOpenThread={vi.fn()} onOpenNote={vi.fn()} />);
      const rail = within(await screen.findByRole("complementary", { name: "File context" }));
      expect(await rail.findByRole("status")).toHaveTextContent("still on its way from another device");
      expect(rail.getByRole("button", { name: /^Open/ })).toBeDisabled();
      expect(rail.getByRole("button", { name: /Save as/ })).toBeDisabled();
      expect(workspaceCommandAvailable("files.open", "files")).toBe(false);
      expect(workspaceCommandAvailable("files.save", "files")).toBe(false);
      expect(workspaceCommandAvailable("files.star", "files")).toBe(true);
      expect(rail.getByRole("button", { name: formatNoteDate("2026-10-02") })).toBeInTheDocument();
      expect(preview).not.toHaveBeenCalled();
    });

    it("does not register open, save, or star commands when no file is selected", async () => {
      vi.spyOn(mailClient, "listFiles").mockResolvedValue({ files: [], total: 0 });
      render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={vi.fn()} />);
      await waitFor(() => expect(screen.getByText("No files yet.")).toBeInTheDocument());
      expect(workspaceCommandAvailable("files.open", "files")).toBe(false);
      expect(workspaceCommandAvailable("files.save", "files")).toBe(false);
      expect(workspaceCommandAvailable("files.star", "files")).toBe(false);
    });
  });

  it("automatically lists distinct attachment occurrences and routes open, download and source actions", async () => {
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[report,copy],total:2});
    const open=vi.spyOn(mailClient,"openAttachment").mockResolvedValue();
    const download=vi.spyOn(mailClient,"saveAttachment").mockResolvedValue();
    const source=vi.fn();
    render(<FilesWorkspace accountId={null} accountIds={[report.accountId]} onOpenThread={source} />);
    const list=await screen.findByRole("list",{name:"File list"});
    await waitFor(() => expect(within(list).getAllByRole("listitem")).toHaveLength(2));
    const rail=within(screen.getByRole("complementary",{name:"File context"}));
    expect(screen.getByRole("complementary",{name:"File context"})).toHaveClass("context-panel");
    expect(rail.getByRole("heading",{name:"File details"}).querySelector(".context-row-glyph[aria-hidden='true'] svg")).toBeInTheDocument();
    expect(screen.queryByText("Download required")).not.toBeInTheDocument();
    expect(rail.getByText(/^PDF document/)).toBeInTheDocument();
    expect(rail.queryByText(/application\/pdf/)).not.toBeInTheDocument();
    fireEvent.click(rail.getByRole("button",{name:"Open"}));
    fireEvent.click(rail.getByRole("button",{name:"Save as…"}));
    fireEvent.click(rail.getByRole("button",{name:/Next quarter/}));
    expect(open).toHaveBeenCalledWith(report.messageId,"report");
    expect(download).toHaveBeenCalledWith(report.messageId,"report"); expect(source).toHaveBeenCalledWith("report-thread");
    const forecastRows=within(list).getAllByRole("button",{name:/^forecast\.pdf/});
    const firstForecast=forecastRows[0];
    if (!firstForecast) throw new Error("expected a forecast.pdf row");
    fireEvent.keyDown(firstForecast,{key:"j"});
    expect(forecastRows[1]).toHaveAttribute("aria-current","true");
  });
  it("queries starred, filename, sender, type, direction, local-day dates and selected accounts without claiming offline retention", async () => {
    const query=vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[],total:0});
    render(<FilesWorkspace accountId={null} accountIds={[report.accountId,"other@example.com"]} onOpenThread={vi.fn()} />);
    fireEvent.change(screen.getByLabelText("Search Files"),{target:{value:"forecast"}});
    fireEvent.click(screen.getByRole("button",{name:"Filters"}));
    expect(screen.getByLabelText("From Date")).toHaveValue("");
    expect(screen.getByLabelText("Through Date")).toHaveValue("");
    fireEvent.change(screen.getByLabelText("Sender"),{target:{value:"alice"}});
    fireEvent.change(screen.getByLabelText("File Type"),{target:{value:"document"}});
    fireEvent.change(screen.getByLabelText("Direction"),{target:{value:"received"}});
    fireEvent.change(screen.getByLabelText("Account"),{target:{value:report.accountId}});
    fireEvent.change(screen.getByLabelText("From Date"),{target:{value:"2026-10-01"}});
    fireEvent.change(screen.getByLabelText("Through Date"),{target:{value:"2026-10-02"}});
    fireEvent.click(screen.getByRole("button",{name:"Starred"}));
    await waitFor(() => expect(query).toHaveBeenLastCalledWith(expect.objectContaining({accountIds:[report.accountId],search:"forecast",sender:"alice",type:"document",direction:"received",starred:true,after:new Date(2026,9,1).toISOString(),before:new Date(2026,9,3).toISOString(),offset:0})));
    fireEvent.click(screen.getByTitle("About Files"));
    expect(screen.getByRole("note",{name:"About Files"})).toBeVisible();
  });
  it("hides calendar invitations by default, says how many, and remembers when they are shown", async () => {
    const query=vi.spyOn(mailClient,"listFiles").mockImplementation(async ({excludeCalendar}) => excludeCalendar ? {files:[],total:0,hiddenCalendar:3} : {files:[invite],total:1,hiddenCalendar:0});
    const props={accountId:report.accountId,accountIds:[report.accountId],onOpenThread:vi.fn()};
    const view=render(<FilesWorkspace {...props} />);
    expect(await screen.findByText(/3 calendar invitations hidden/)).toBeInTheDocument();
    expect(screen.getByText("No files yet.")).toBeInTheDocument();
    expect(query).toHaveBeenLastCalledWith(expect.objectContaining({excludeCalendar:true}));
    fireEvent.click(screen.getByRole("button",{name:"Show invitations"}));
    await waitFor(() => expect(query).toHaveBeenLastCalledWith(expect.not.objectContaining({excludeCalendar:true})));
    expect(await screen.findByRole("button",{name:/^Weekly sync/})).toBeInTheDocument();
    expect(screen.queryByText(/invitations? hidden/)).not.toBeInTheDocument();
    view.unmount();
    render(<FilesWorkspace {...props} />);
    fireEvent.click(screen.getByRole("button",{name:"Filters"}));
    expect(screen.getByRole("checkbox",{name:"Include Invitations"})).toBeChecked();
    fireEvent.click(screen.getByRole("checkbox",{name:"Include Invitations"}));
    await waitFor(() => expect(query).toHaveBeenLastCalledWith(expect.objectContaining({excludeCalendar:true})));
  });
  it("includes invitations when the Calendar type or the Starred view asks for them", async () => {
    const query=vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[],total:0});
    render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={vi.fn()} />);
    fireEvent.click(screen.getByRole("button",{name:"Filters"}));
    fireEvent.change(screen.getByLabelText("File Type"),{target:{value:"calendar"}});
    await waitFor(() => expect(query).toHaveBeenLastCalledWith(expect.objectContaining({type:"calendar"})));
    expect(query).toHaveBeenLastCalledWith(expect.not.objectContaining({excludeCalendar:true}));
    fireEvent.change(screen.getByLabelText("File Type"),{target:{value:""}});
    fireEvent.click(screen.getByRole("button",{name:"Starred"}));
    await waitFor(() => expect(query).toHaveBeenLastCalledWith(expect.objectContaining({type:"",starred:true})));
    expect(query).toHaveBeenLastCalledWith(expect.not.objectContaining({excludeCalendar:true}));
  });
  it("names an invitation by its meeting and keeps the filename beside it", async () => {
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[invite,report],total:2});
    render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={vi.fn()} />);
    const list=within(await screen.findByRole("list",{name:"File list"}));
    const row=await list.findByRole("button",{name:/^Weekly sync/});
    expect(row).toHaveTextContent("Weekly sync(invite.ics)");
    expect(row).not.toHaveTextContent("Invitation:");
    expect(list.getByRole("button",{name:/^forecast\.pdf/})).toBeInTheDocument();
    const rail=within(screen.getByRole("complementary",{name:"File context"}));
    expect(rail.getByRole("heading",{name:"Weekly sync"})).toBeInTheDocument();
    expect(rail.getByText(/Calendar invitation · invite\.ics/)).toBeInTheDocument();
  });
  it("re-reads every loaded page when a sync or star change refreshes the list", async () => {
    const make=(index:number):WorkspaceFile=>({...report,messageId:`m${index}`,attachment:{...report.attachment,id:`a${index}`,filename:`file-${index}.pdf`}});
    let rows=Array.from({length:60},(_,index)=>make(index));
    const query=vi.spyOn(mailClient,"listFiles").mockImplementation(async ({offset=0,limit=50})=>({files:rows.slice(offset,offset+limit),total:rows.length}));
    const fileStars=vi.spyOn(mailClient,"fileStars").mockResolvedValue([]);
    const props={accountId:report.accountId,accountIds:[report.accountId],onOpenThread:vi.fn()};
    const view=render(<FilesWorkspace {...props} refreshKey="1" />);
    fireEvent.click(await screen.findByRole("button",{name:"Load more files"}));
    const list=within(screen.getByRole("list",{name:"File list"}));
    await waitFor(() => expect(list.getAllByRole("listitem")).toHaveLength(60));
    rows=[make(100),...rows.slice(1)];
    query.mockClear();
    view.rerender(<FilesWorkspace {...props} refreshKey="2" />);
    await waitFor(() => expect(list.getByRole("button",{name:/^file-100\.pdf/})).toBeInTheDocument());
    expect(list.queryByRole("button",{name:/^file-0\.pdf/})).not.toBeInTheDocument();
    expect(list.getAllByRole("listitem")).toHaveLength(60);
    expect(query.mock.calls.map(([request]) => request.offset)).toEqual([0,50]);
    rows=rows.slice(0,55);
    query.mockClear();
    act(() => { window.dispatchEvent(new Event("threestrands:files-changed")); });
    await waitFor(() => expect(list.getAllByRole("listitem")).toHaveLength(55));
    expect(query.mock.calls.map(([request]) => request.offset)).toEqual([0,50]);
    expect(screen.getByRole("heading",{name:"55 files"})).toBeInTheDocument();
    expect(fileStars).not.toHaveBeenCalled();
  });
  it("sends only a file row's Enter to the context rail and leaves other buttons to activate natively", async () => {
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[report,copy],total:2});
    const focus=vi.fn();
    window.addEventListener("threestrands:focus-context",focus);
    try {
      render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={vi.fn()} />);
      const list=within(await screen.findByRole("list",{name:"File list"}));
      await waitFor(() => expect(list.getAllByRole("listitem")).toHaveLength(2));
      const star=list.getAllByRole("button",{name:"Star forecast.pdf"})[0];
      if (!star) throw new Error("expected a star button");
      for (const control of [star,screen.getByRole("button",{name:"Starred"})]) {
        expect(fireEvent.keyDown(control,{key:"Enter"})).toBe(true);
      }
      expect(focus).not.toHaveBeenCalled();
      const second=list.getAllByRole("button",{name:/^forecast\.pdf/})[1];
      if (!second) throw new Error("expected a second forecast.pdf row");
      expect(fireEvent.keyDown(second,{key:"Enter"})).toBe(false);
      expect(second).toHaveAttribute("aria-current","true");
      expect(focus).toHaveBeenCalledTimes(1);
    } finally { window.removeEventListener("threestrands:focus-context",focus); }
  });
  it("rolls back a failed star and updates both visible representations after a successful retry", async () => {
    const query=vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[report],total:1});
    const star=vi.spyOn(mailClient,"setFileStar").mockRejectedValueOnce(new Error("Disk full")).mockResolvedValue();
    vi.spyOn(mailClient,"fileStars").mockResolvedValue([[report.messageId,report.attachment.id]]);
    render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={vi.fn()} />);
    const list=within(screen.getByRole("list",{name:"File list"}));
    fireEvent.click(await list.findByRole("button",{name:"Star forecast.pdf"}));
    await screen.findByRole("alert");
    expect(list.getByRole("button",{name:"Star forecast.pdf"})).toHaveAttribute("aria-pressed","false");
    query.mockResolvedValue({files:[{...report,starred:true}],total:1});
    fireEvent.click(list.getByRole("button",{name:"Star forecast.pdf"}));
    await waitFor(() => expect(screen.getAllByRole("button",{name:"Unstar forecast.pdf"})).toHaveLength(2));
    expect(star).toHaveBeenLastCalledWith(report.accountId,report.messageId,"report",true);
  });
  it("keeps source markup as text and restores file selection and filters after a source-email jump", async () => {
    const hostile={...copy,attachment:{...copy.attachment,filename:'<img src=x onerror=alert(1)>.pdf'}};
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[report,hostile],total:2});
    const sessions={current:new Map<string,FilesWorkspaceSnapshot>()};
    const props={accountId:report.accountId,accountIds:[report.accountId],onOpenThread:vi.fn(),sessions};
    const view=render(<FilesWorkspace {...props} />);
    await screen.findByRole("button",{name:/^<img src=x/});
    fireEvent.click(screen.getByRole("button",{name:/^<img src=x/}));
    expect(view.container.querySelector("img")).toBeNull();
    view.unmount();
    render(<FilesWorkspace {...props} />);
    await waitFor(() => expect(within(screen.getByRole("complementary",{name:"File context"})).getByRole("heading",{name:hostile.attachment.filename})).toBeInTheDocument());
  });
  it("names the source conversation by its subject alone, without repeating the sender and date above it", async () => {
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[report],total:1});
    const onOpenThread=vi.fn();
    render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={onOpenThread} />);
    const source=await screen.findByRole("region",{name:"Source conversation"});
    expect(source).toHaveTextContent(report.subject);
    expect(source).not.toHaveTextContent("Alice");
    expect(source.querySelector("time, .context-row-date")).toBeNull();
    fireEvent.click(within(source).getByRole("button",{name:new RegExp(report.subject)}));
    expect(onOpenThread).toHaveBeenCalledWith(report.threadId);
  });
  it("re-reads the remembered number of files on return instead of showing ones that may since be spam", async () => {
    const page=(offset:number,count:number)=>Array.from({length:count},(_,index)=>({...report,messageId:`m-${offset+index}`,attachment:{...report.attachment,id:`a-${offset+index}`,filename:`file-${offset+index}.pdf`}}));
    const query=vi.spyOn(mailClient,"listFiles").mockImplementation(async ({offset=0}) => ({files:offset===0?page(0,50):page(50,10),total:60}));
    const sessions={current:new Map<string,FilesWorkspaceSnapshot>()};
    const props={accountId:report.accountId,accountIds:[report.accountId],onOpenThread:vi.fn(),sessions};
    const view=render(<FilesWorkspace {...props} />);
    await screen.findByRole("button",{name:/^file-0\.pdf/});
    fireEvent.click(screen.getByRole("button",{name:"Load more files"}));
    await screen.findByRole("button",{name:/^file-59\.pdf/});
    fireEvent.click(screen.getByRole("button",{name:/^file-55\.pdf/}));
    view.unmount();

    // file-0's conversation was marked spam while Files was closed.
    query.mockClear();
    query.mockImplementation(async ({offset=0}) => ({files:offset===0?page(1,50):page(51,9),total:59}));
    render(<FilesWorkspace {...props} />);
    expect(screen.queryByRole("button",{name:/^file-0\.pdf/})).not.toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent("Loading files…");
    await screen.findByRole("button",{name:/^file-59\.pdf/});
    expect(query.mock.calls.map(([request]) => request.offset)).toEqual([0,50]);
    expect(screen.queryByRole("button",{name:/^file-0\.pdf/})).not.toBeInTheDocument();
    expect(screen.getByRole("button",{name:/^file-55\.pdf/})).toHaveAttribute("aria-current","true");
  });
  it("keeps secondary filters collapsed and lets users remove active filters without clearing search or stars", async () => {
    const query=vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[],total:0});
    render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={vi.fn()} />);
    expect(screen.getByRole("searchbox",{name:"Search Files"})).toBeVisible();
    expect(screen.queryByRole("group",{name:"File filters"})).not.toBeInTheDocument();
    expect(screen.getByTitle("About Files").closest("details")).not.toHaveAttribute("open");
    fireEvent.change(screen.getByRole("searchbox",{name:"Search Files"}),{target:{value:"forecast"}});
    fireEvent.click(screen.getByRole("button",{name:"Starred"}));
    fireEvent.click(screen.getByRole("button",{name:"Filters"}));
    fireEvent.change(screen.getByLabelText("Sender"),{target:{value:"alice"}});
    fireEvent.change(screen.getByLabelText("File Type"),{target:{value:"document"}});
    fireEvent.keyDown(screen.getByLabelText("Sender"),{key:"Escape"});
    expect(screen.queryByRole("group",{name:"File filters"})).not.toBeInTheDocument();
    expect(screen.getByRole("button",{name:/^Filters/})).toHaveFocus();
    const active=within(screen.getByRole("group",{name:"Active file filters"}));
    fireEvent.click(active.getByRole("button",{name:"Remove Sender: alice filter"}));
    await waitFor(()=>expect(query).toHaveBeenLastCalledWith(expect.objectContaining({search:"forecast",sender:"",type:"document",starred:true})));
    fireEvent.click(active.getByRole("button",{name:"Clear filters"}));
    await waitFor(()=>expect(query).toHaveBeenLastCalledWith(expect.objectContaining({search:"forecast",sender:"",type:"",starred:true})));
    expect(screen.queryByRole("group",{name:"Active file filters"})).not.toBeInTheDocument();
  });
  it("shows clean sender names and keeps addresses in details, without repeating a single account in every row", async () => {
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[report],total:1});
    const {container}=render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={vi.fn()} />);
    const row=await screen.findByRole("listitem");
    // DESIGN: hover text may show the email address when it adds information beyond the visible sender name.
    expect(within(row).getByText("Alice")).toHaveAttribute("title", report.sender);
    expect(row).not.toHaveTextContent("alice@example.com");
    expect(row).not.toHaveTextContent(report.accountId);
    expect(within(screen.getByRole("complementary",{name:"File context"})).getByText("alice@example.com")).toHaveClass("file-detail-sender-email");
    expect(container.querySelector(".file-list-heading-main")).toHaveTextContent("FilenameSenderDateSize");
    expect(container.querySelector(".context-row-wrap")).toHaveTextContent(report.subject);
  });
  it("opens another sender in Contacts from the details and keeps the user's own address plain", async () => {
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[report],total:1});
    vi.spyOn(mailClient,"resolveContactIds").mockResolvedValue({"alice@example.com":"contact:alice"});
    const onOpenContact=vi.fn();
    const view=render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={vi.fn()} onOpenContact={onOpenContact} />);
    const details=within(await screen.findByRole("complementary",{name:"File context"}));
    const sender=await details.findByRole("button",{name:"Alice"});
    expect(sender).toHaveAccessibleDescription("Opens in Contacts");
    fireEvent.focus(sender);
    expect(await screen.findByRole("group",{name:"Contact card for Alice"})).toBeInTheDocument();
    fireEvent.click(sender);
    await waitFor(() => expect(onOpenContact).toHaveBeenCalledWith("contact:alice"));
    view.unmount();

    const sent={...report,sender:"Me <you@example.com>",direction:"sent" as const};
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[sent],total:1});
    render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={vi.fn()} onOpenContact={onOpenContact} />);
    const own=within(await screen.findByRole("complementary",{name:"File context"}));
    await waitFor(() => expect(own.getAllByText("Me").length).toBeGreaterThan(0));
    expect(own.queryByRole("button",{name:"Me"})).not.toBeInTheDocument();
  });
  it("opens an unsaved sender as their mail-derived contact", async () => {
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[report],total:1});
    vi.spyOn(mailClient,"resolveContactIds").mockResolvedValue({});
    const onOpenContact=vi.fn();
    render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={vi.fn()} onOpenContact={onOpenContact} />);
    fireEvent.click(await within(await screen.findByRole("complementary",{name:"File context"})).findByRole("button",{name:"Alice"}));
    await waitFor(() => expect(onOpenContact).toHaveBeenCalledWith("derived:alice@example.com"));
  });
  it("labels the details star as a button beside Open and Save as", async () => {
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[report],total:1});
    const {container}=render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={vi.fn()} />);
    await waitFor(() => expect(container.querySelector(".file-detail-actions")).not.toBeNull());
    const actions=container.querySelector<HTMLElement>(".file-detail-actions")!;
    const star=within(actions).getByRole("button",{name:"Star forecast.pdf"});
    expect(star).toHaveClass("btn");
    expect(star).toHaveTextContent("Star");
    expect(within(actions).getAllByRole("button").map((button) => button.textContent)).toEqual(["Open","Save as…","Star"]);
    // Opening is what people come for, so it is the one primary action.
    expect(within(actions).getByRole("button",{name:"Open"})).toHaveClass("btn","btn-primary");
    for (const name of ["Save as…","Star forecast.pdf"]) expect(within(actions).getByRole("button",{name})).not.toHaveClass("btn-primary");
  });
  // The risky-file warning is the one unnamed note; the Files help panel is a named note.
  const riskWarnings=()=>screen.queryAllByRole("note").filter((note)=>!note.hasAttribute("aria-label"));
  it("warns about a risky file and leaves confirmation to the native open", async () => {
    const risky={...report,attachment:{...report.attachment,id:"risky",filename:"Secure Message.html",mimeType:"text/html"}};
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[risky],total:1});
    const open=vi.spyOn(mailClient,"openAttachment").mockResolvedValue();
    render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={vi.fn()} />);
    await waitFor(() => expect(riskWarnings()).toHaveLength(1));
    expect(riskWarnings()[0]).toHaveTextContent("imitate sign-in forms");
    fireEvent.click(screen.getByRole("button",{name:"Open"}));
    expect(open).toHaveBeenCalledWith(risky.messageId,"risky");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });
  it("shows no warning for an ordinary file", async () => {
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[report],total:1});
    const open=vi.spyOn(mailClient,"openAttachment").mockResolvedValue();
    render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button",{name:"Open"}));
    expect(open).toHaveBeenCalledWith(report.messageId,"report");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(riskWarnings()).toHaveLength(0);
  });
  it("marks a received file's source conversation as spam, and offers no spam action for sent files", async () => {
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[report],total:1});
    const onReportSpam=vi.fn();
    const view=render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={vi.fn()} onReportSpam={onReportSpam} />);
    fireEvent.click(await screen.findByRole("button",{name:"Mark Spam"}));
    expect(onReportSpam).toHaveBeenCalledWith(report.threadId);
    view.unmount();
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[{...report,direction:"sent"}],total:1});
    render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={vi.fn()} onReportSpam={onReportSpam} />);
    await screen.findByRole("button",{name:"Open"});
    expect(screen.queryByRole("button",{name:"Mark Spam"})).not.toBeInTheDocument();
  });
  it("shows the selected file's preview at the top of its details", async () => {
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[report],total:1});
    vi.spyOn(mailClient,"filePreview").mockResolvedValue("data:image/png;base64,iVBORw0KGgo=");
    const {container}=render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={vi.fn()} />);
    await waitFor(() => expect(container.querySelector(".file-detail > .file-detail-preview:first-child img")).not.toBeNull());
    expect(mailClient.filePreview).toHaveBeenCalledWith(report.messageId,"report");
  });
  it("labels accounts in the merged view so otherwise identical files remain distinguishable", async () => {
    const other={...copy,accountId:"other@example.com"};
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[report,other],total:2});
    render(<FilesWorkspace accountId={null} accountIds={[report.accountId,other.accountId]} onOpenThread={vi.fn()} />);
    await waitFor(()=>expect(screen.getAllByRole("listitem")).toHaveLength(2));
    const rows=screen.getAllByRole("listitem");
    expect(rows[0]).toHaveTextContent(report.accountId); expect(rows[1]).toHaveTextContent(other.accountId);
  });
  it("shows availability only in the selected file's details when it matters", async () => {
    const query=vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[report],total:1});
    const connection=vi.spyOn(navigator,"onLine","get").mockReturnValue(true);
    const props={accountId:report.accountId,accountIds:[report.accountId],onOpenThread:vi.fn()};
    const view=render(<FilesWorkspace {...props} refreshKey="1" />);
    await screen.findByRole("listitem");
    expect(screen.queryByText("Download required")).not.toBeInTheDocument();
    expect(screen.queryByText("Availability not yet known")).not.toBeInTheDocument();
    connection.mockReturnValue(false); act(()=>{window.dispatchEvent(new Event("offline"));});
    expect(within(screen.getByRole("complementary",{name:"File context"})).getByRole("status")).toHaveTextContent("Connect to the internet to open this file.");
    expect(within(screen.getByRole("listitem")).queryByRole("status")).not.toBeInTheDocument();
    connection.mockReturnValue(true); act(()=>{window.dispatchEvent(new Event("online"));});
    expect(screen.queryByText("Connect to the internet to open this file.")).not.toBeInTheDocument();
    query.mockResolvedValue({files:[{...report,availability:"offline"}],total:1});
    view.rerender(<FilesWorkspace {...props} refreshKey="2" />);
    expect(await screen.findByText("Available offline")).toBeInTheDocument();
    connection.mockReturnValue(false); act(()=>{window.dispatchEvent(new Event("offline"));});
    expect(screen.getByRole("button",{name:"Open"})).toBeEnabled();
    expect(screen.queryByText("Connect to the internet to open this file.")).not.toBeInTheDocument();
  });
  it("shows unrestricted dates explicitly and removes date restrictions with the filter chips", async () => {
    const query=vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[],total:0});
    render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={vi.fn()} />);
    fireEvent.click(screen.getByRole("button",{name:"Filters"}));
    for (const label of ["From Date","Through Date"]) {
      expect(screen.getByLabelText(label)).toHaveValue("");
      expect(screen.getByLabelText(label)).toHaveAttribute("aria-description","Any date");
    }
    expect(screen.getAllByText("Any date")).toHaveLength(2);
    fireEvent.change(screen.getByLabelText("From Date"),{target:{value:"2026-10-01"}});
    expect(screen.getByLabelText("From Date")).not.toHaveAttribute("aria-description");
    const from = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", year: "numeric" }).format(new Date(2026, 9, 1));
    expect(screen.getByRole("button", { name: `Remove From: ${from} filter` })).toBeInTheDocument();
    fireEvent.change(screen.getByLabelText("Through Date"), { target: { value: "2027-01-05" } });
    const through = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", year: "numeric" }).format(new Date(2027, 0, 5));
    fireEvent.click(screen.getByRole("button", { name: `Remove Through: ${through} filter` }));
    fireEvent.click(screen.getByRole("button",{name:/Remove From:/}));
    expect(screen.getByLabelText("From Date")).toHaveValue("");
    await waitFor(()=>expect(query).toHaveBeenCalled());
    expect(query.mock.calls.at(-1)?.[0].after).toBeUndefined();
    expect(query.mock.calls.at(-1)?.[0].before).toBeUndefined();
  });
  it("keeps the previous rows and details while a new query loads, then replaces them", async () => {
    const other: WorkspaceFile = { ...report, messageId: "files-other", attachment: { ...report.attachment, id: "other", filename: "budget.xlsx" } };
    let resolveSecond!: (value: { files: WorkspaceFile[]; total: number }) => void;
    const second = new Promise<{ files: WorkspaceFile[]; total: number }>((resolve) => { resolveSecond = resolve; });
    const query = vi.spyOn(mailClient, "listFiles").mockResolvedValueOnce({ files: [report], total: 1 }).mockImplementationOnce(() => second);
    render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={vi.fn()} />);
    const list = within(await screen.findByRole("list", { name: "File list" }));
    await list.findByRole("button", { name: /^forecast\.pdf/ });
    fireEvent.change(screen.getByLabelText("Search Files"), { target: { value: "budget" } });
    await waitFor(() => expect(query).toHaveBeenLastCalledWith(expect.objectContaining({ search: "budget", offset: 0 })));
    // The previous page and its details stay up while the new query is in flight.
    expect(list.getByRole("button", { name: /^forecast\.pdf/ })).toBeInTheDocument();
    expect(within(screen.getByRole("complementary", { name: "File context" })).getByRole("heading", { name: "forecast.pdf" })).toBeInTheDocument();
    await act(async () => resolveSecond({ files: [other], total: 1 }));
    expect(await list.findByRole("button", { name: /^budget\.xlsx/ })).toBeInTheDocument();
    expect(list.queryByRole("button", { name: /^forecast\.pdf/ })).not.toBeInTheDocument();
    expect(within(screen.getByRole("complementary", { name: "File context" })).getByRole("heading", { name: "budget.xlsx" })).toBeInTheDocument();
  });
  it("clears the previous rows when a new query fails, but keeps them when a reload of the same query fails", async () => {
    const query = vi.spyOn(mailClient, "listFiles").mockResolvedValue({ files: [report], total: 1 });
    const props = { accountId: report.accountId, accountIds: [report.accountId], onOpenThread: vi.fn() };
    const view = render(<FilesWorkspace {...props} refreshKey="1" />);
    expect(await screen.findByRole("button", { name: /^forecast\.pdf/ })).toBeInTheDocument();
    query.mockRejectedValueOnce(new Error("Reload failed"));
    view.rerender(<FilesWorkspace {...props} refreshKey="2" />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Reload failed");
    expect(screen.getByRole("button", { name: /^forecast\.pdf/ })).toBeInTheDocument();
    query.mockRejectedValueOnce(new Error("Search failed"));
    fireEvent.change(screen.getByLabelText("Search Files"), { target: { value: "budget" } });
    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("Search failed"));
    expect(screen.queryByRole("button", { name: /^forecast\.pdf/ })).not.toBeInTheDocument();
    expect(within(screen.getByRole("complementary", { name: "File context" })).queryByRole("heading", { name: "forecast.pdf" })).not.toBeInTheDocument();
  });
  it("keeps the loaded rows when Load More fails", async () => {
    vi.spyOn(mailClient, "listFiles").mockImplementation(async ({ offset = 0 }) => offset ? Promise.reject(new Error("Paging failed")) : { files: [report], total: 2 });
    render(<FilesWorkspace accountId={report.accountId} accountIds={[report.accountId]} onOpenThread={vi.fn()} />);
    expect(await screen.findByRole("button", { name: /^forecast\.pdf/ })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Load more files" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Paging failed");
    expect(screen.getByRole("button", { name: /^forecast\.pdf/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Load more files" })).toBeEnabled();
  });

});
