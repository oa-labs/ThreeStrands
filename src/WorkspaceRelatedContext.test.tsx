import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { WorkspaceRelatedContext } from "./WorkspaceRelatedContext";
import { mailClient } from "./data/client";
import type { WorkspaceConversation, WorkspaceContextTarget, WorkspaceFile } from "./domain";

const meeting=(id:string,title:string,sourceMessageId?:string):WorkspaceContextTarget=>({kind:"meeting",event:{id,title,sourceMessageId,accountId:"calendar@example.com",start:"2026-10-13T10:00:00Z",end:"2026-10-13T11:00:00Z",allDay:false,attendees:["alice@example.com"]}});
const task=(title:string):WorkspaceContextTarget=>({kind:"task",task:{id:"t1",accountId:"work@example.com",threadId:null,subjectSnapshot:null,title,kind:"action",dueKind:"none",status:"open",createdAt:"2026-10-01T10:00:00Z",updatedAt:"2026-10-01T10:00:00Z"}});
describe("automatic workspace context", () => {
  afterEach(()=>{cleanup();vi.restoreAllMocks();localStorage.clear();});
  it("ignores an old selection's late results and keeps conversations when file retrieval fails",async()=>{
    let resolveFirst!:(value:WorkspaceConversation[])=>void;
    const candidates=vi.spyOn(mailClient,"contextCandidates").mockImplementationOnce(()=>new Promise((resolve)=>{resolveFirst=resolve;})).mockResolvedValue([{threadId:"new",accountId:"work@example.com",subject:"Orion forecast",sentAt:"2026-10-01T10:00:00Z",participants:["alice@example.com"]}]);
    vi.spyOn(mailClient,"listFiles").mockRejectedValue(new Error("Files unavailable"));
    const props={accountIds:["work@example.com"],onOpenThread:vi.fn()};
    const view=render(<WorkspaceRelatedContext {...props} target={meeting("first","Atlas forecast")} />);
    await waitFor(()=>expect(candidates).toHaveBeenCalledTimes(1));
    view.rerender(<WorkspaceRelatedContext {...props} target={meeting("second","Orion forecast")} />);
    await screen.findByRole("button",{name:/Orion forecast/});
    await act(async()=>resolveFirst([{threadId:"old",accountId:"work@example.com",subject:"Atlas forecast",sentAt:"2026-10-01T10:00:00Z",participants:["alice@example.com"]}]));
    expect(screen.queryByRole("button",{name:/Atlas forecast/})).not.toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("Files unavailable");
  });
  it("lists a meeting's source conversation first and puts its attachments ahead", async () => {
    const contextCandidates=vi.spyOn(mailClient,"contextCandidates").mockResolvedValue([
      {threadId:"atlas",accountId:"work@example.com",subject:"Atlas forecast",sentAt:"2026-10-01T10:00:00Z",participants:["alice@example.com"]},
      {threadId:"lunch",accountId:"work@example.com",subject:"Lunch?",sentAt:"2026-01-01T10:00:00Z",participants:[],source:true}]);
    const listFiles=vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[],total:0});
    const onOpenThread=vi.fn();
    render(<WorkspaceRelatedContext accountIds={["work@example.com"]} onOpenThread={onOpenThread} target={meeting("e","Atlas forecast","msg-1")} />);
    const rows=within(await screen.findByRole("region",{name:/Conversations/})).getAllByRole("button",{name:/Lunch|Atlas/});
    expect(rows[0]).toHaveTextContent("Lunch?");
    expect(rows[0]).toHaveTextContent("From source conversation");
    expect(contextCandidates).toHaveBeenCalledWith(expect.objectContaining({sourceMessageId:"msg-1"}));
    await waitFor(()=>expect(listFiles).toHaveBeenCalledWith(expect.objectContaining({priorityMessageId:"msg-1"})));
  });
  it("counts every related file and reaches the ones past the first rows",async()=>{
    vi.spyOn(mailClient,"contextCandidates").mockResolvedValue([{threadId:"atlas",accountId:"work@example.com",subject:"Atlas forecast",sentAt:"2026-10-01T10:00:00Z",participants:["alice@example.com"]}]);
    const files:WorkspaceFile[]=Array.from({length:8},(_,index)=>({accountId:"work@example.com",messageId:`m${index}`,threadId:"atlas",subject:"Atlas forecast",sentAt:`2026-10-0${index+1}T10:00:00Z`,sender:"alice@example.com",direction:"received",attachment:{id:"part:0.1",filename:`atlas-${index}.pdf`,mimeType:"application/pdf",size:10},starred:false,availability:"unknown"}));
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files,total:files.length});
    render(<WorkspaceRelatedContext accountIds={["work@example.com"]} onOpenThread={vi.fn()} target={meeting("atlas","Atlas forecast")} />);
    const section=within(await screen.findByRole("region",{name:/Files/}));
    expect(section.getAllByRole("button",{name:/^atlas-\d\.pdf/})).toHaveLength(6);
    fireEvent.click(section.getByRole("button",{name:"Show 2 more"}));
    expect(section.getAllByRole("button",{name:/^atlas-\d\.pdf/})).toHaveLength(8);
  });
  it("names an invitation by its meeting, as Files does, and keeps the filename on its actions",async()=>{
    vi.spyOn(mailClient,"contextCandidates").mockResolvedValue([{threadId:"atlas",accountId:"work@example.com",subject:"Atlas forecast",sentAt:"2026-10-01T10:00:00Z",participants:["alice@example.com"]}]);
    const file=(id:string,subject:string,filename:string,mimeType:string):WorkspaceFile=>({accountId:"work@example.com",messageId:id,threadId:"atlas",subject,sentAt:"2026-10-01T10:00:00Z",sender:"alice@example.com",direction:"received",attachment:{id:"part:0.1",filename,mimeType,size:10},starred:false,availability:"unknown"});
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[file("m1","Invitation: Atlas forecast @ Tue Oct 13, 2026 10am","invite.ics","text/calendar"),file("m2","Atlas forecast deck","atlas.pdf","application/pdf")],total:2});
    render(<WorkspaceRelatedContext accountIds={["work@example.com"]} onOpenThread={vi.fn()} target={task("Prepare Atlas forecast")} />);
    const section=within(await screen.findByRole("region",{name:/Files/}));
    expect(section.getByRole("button",{name:/^Atlas forecastOct/})).toBeInTheDocument();
    expect(section.queryByRole("button",{name:/^invite\.ics/})).not.toBeInTheDocument();
    expect(section.getByRole("button",{name:"Star invite.ics"})).toBeInTheDocument();
    // Other files keep their filename even when the email is about the same meeting.
    expect(section.getByRole("button",{name:/^atlas\.pdf/})).toBeInTheDocument();
  });
  it("leaves a meeting's invitation files out of its Files and says a shared reason once per section",async()=>{
    vi.spyOn(mailClient,"contextCandidates").mockResolvedValue(["w10","w11","deck"].map((threadId)=>({threadId,accountId:"work@example.com",subject:`Atlas sync ${threadId}`,sentAt:"2026-10-01T10:00:00Z",participants:["alice@example.com"]})));
    const file=(id:string,subject:string,filename:string,mimeType:string,sentAt:string):WorkspaceFile=>({accountId:"work@example.com",messageId:id,threadId:id,subject,sentAt,sender:"alice@example.com",direction:"received",attachment:{id:"part:0.1",filename,mimeType,size:10},starred:false,availability:"unknown"});
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[
      file("w10","Invitation: Atlas sync - Week 10","invite.ics","text/calendar","2026-10-12T10:00:00Z"),
      file("w11","Invitation: Atlas sync - Week 11","invite.ics","text/calendar","2026-10-05T10:00:00Z"),
      file("deck","Atlas sync deck","atlas.pdf","application/pdf","2026-10-01T10:00:00Z"),
    ],total:3});
    render(<WorkspaceRelatedContext accountIds={["work@example.com"]} onOpenThread={vi.fn()} target={meeting("w11","Atlas sync - Week 11")} />);
    const files=await screen.findByRole("region",{name:/Files/});
    expect(within(files).getAllByRole("button",{name:/^(Atlas sync|atlas\.pdf)/}).map((row)=>row.querySelector(".context-row-title")?.textContent)).toEqual(["atlas.pdf"]);
    expect(within(files).getByText("Matching topic and attendees")).toHaveClass("context-section-note");
    expect(files.querySelectorAll(".context-row")[0]).not.toHaveTextContent("Matching topic");
    const conversations=screen.getByRole("region",{name:/Conversations/});
    expect(within(conversations).getAllByText("Matching topic and attendees")).toHaveLength(1);
  });
  it("keeps conversations and files during a same-target reload, without a finding line above them",async()=>{
    const atlas={threadId:"atlas",accountId:"work@example.com",subject:"Atlas forecast",sentAt:"2026-10-01T10:00:00Z",participants:["alice@example.com"]};
    const candidates=vi.spyOn(mailClient,"contextCandidates").mockResolvedValue([atlas]);
    const file:WorkspaceFile={accountId:"work@example.com",messageId:"m1",threadId:"atlas",subject:"Atlas forecast",sentAt:"2026-10-01T10:00:00Z",sender:"alice@example.com",direction:"received",attachment:{id:"part:0.1",filename:"atlas.pdf",mimeType:"application/pdf",size:10},starred:false,availability:"unknown"};
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[file],total:1});
    render(<WorkspaceRelatedContext accountIds={["work@example.com"]} onOpenThread={vi.fn()} target={meeting("atlas","Atlas forecast")} />);
    expect(await screen.findByRole("button",{name:/Atlas forecast/})).toBeInTheDocument();
    expect(await screen.findByRole("region",{name:/Files/})).toBeInTheDocument();
    let resolveSecond!:(value:WorkspaceConversation[])=>void;
    const second=new Promise<WorkspaceConversation[]>((resolve)=>{resolveSecond=resolve;});
    candidates.mockImplementationOnce(()=>second);
    act(()=>{window.dispatchEvent(new Event("threestrands:files-changed"));});
    await waitFor(()=>expect(candidates).toHaveBeenCalledTimes(2));
    expect(screen.getByRole("button",{name:/Atlas forecast/})).toBeInTheDocument();
    expect(screen.getByRole("region",{name:/Files/})).toBeInTheDocument();
    expect(screen.queryByText(/Finding related information/)).not.toBeInTheDocument();
    await act(async()=>resolveSecond([{...atlas,subject:"Atlas deck"}]));
    expect(await screen.findByRole("button",{name:/Atlas deck/})).toBeInTheDocument();
  });
  it("clears the previous target's rows at once while the new target loads",async()=>{
    const candidates=vi.spyOn(mailClient,"contextCandidates").mockResolvedValue([{threadId:"atlas",accountId:"work@example.com",subject:"Atlas forecast",sentAt:"2026-10-01T10:00:00Z",participants:["alice@example.com"]}]);
    const file:WorkspaceFile={accountId:"work@example.com",messageId:"m1",threadId:"atlas",subject:"Atlas forecast",sentAt:"2026-10-01T10:00:00Z",sender:"alice@example.com",direction:"received",attachment:{id:"part:0.1",filename:"atlas.pdf",mimeType:"application/pdf",size:10},starred:false,availability:"unknown"};
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[file],total:1});
    const props={accountIds:["work@example.com"],onOpenThread:vi.fn()};
    const view=render(<WorkspaceRelatedContext {...props} target={meeting("first","Atlas forecast")} />);
    expect(await screen.findByRole("button",{name:/Atlas forecast/})).toBeInTheDocument();
    expect(await screen.findByRole("region",{name:/Files/})).toBeInTheDocument();
    let resolveSecond!:(value:WorkspaceConversation[])=>void;
    const second=new Promise<WorkspaceConversation[]>((resolve)=>{resolveSecond=resolve;});
    candidates.mockImplementationOnce(()=>second);
    // Watches every commit, including the one before the new target's effect runs.
    const added:string[]=[];
    const observer=new MutationObserver((records)=>{for(const record of records)for(const node of record.addedNodes)added.push(node.textContent??"");});
    observer.observe(view.container,{childList:true,subtree:true});
    view.rerender(<WorkspaceRelatedContext {...props} target={meeting("second","Orion forecast")} />);
    for(const record of observer.takeRecords())for(const node of record.addedNodes)added.push(node.textContent??"");
    observer.disconnect();
    expect(added.join(" ")).not.toMatch(/No related information/);
    expect(screen.getByText(/Finding related information/)).toBeInTheDocument();
    expect(screen.queryByRole("button",{name:/Atlas forecast/})).not.toBeInTheDocument();
    expect(screen.queryByRole("region",{name:/Files/})).not.toBeInTheDocument();
    await act(async()=>resolveSecond([{threadId:"orion",accountId:"work@example.com",subject:"Orion forecast",sentAt:"2026-10-01T10:00:00Z",participants:["alice@example.com"]}]));
    expect(await screen.findByRole("button",{name:/Orion forecast/})).toBeInTheDocument();
  });
  it("leaves files already pinned to the task out of Files",async()=>{
    vi.spyOn(mailClient,"contextCandidates").mockResolvedValue([{threadId:"atlas",accountId:"work@example.com",subject:"Atlas forecast",sentAt:"2026-10-01T10:00:00Z",participants:["alice@example.com"]}]);
    const file=(messageId:string,filename:string):WorkspaceFile=>({accountId:"work@example.com",messageId,threadId:"atlas",subject:"Atlas forecast",sentAt:"2026-10-01T10:00:00Z",sender:"alice@example.com",direction:"received",attachment:{id:"part:0.1",filename,mimeType:"application/pdf",size:10},starred:false,availability:"unknown"});
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[file("m1","pinned.pdf"),file("m2","other.pdf")],total:2});
    render(<WorkspaceRelatedContext accountIds={["work@example.com"]} onOpenThread={vi.fn()} target={task("Prepare Atlas forecast")} pinnedAttachments={[{sourceMessageId:"m1",sourceAttachmentId:"part:0.1"}]} />);
    const sectionEl=await screen.findByRole("region",{name:/Files/});
    const section=within(sectionEl);
    expect(section.queryByRole("button",{name:/pinned\.pdf/})).not.toBeInTheDocument();
    expect(section.getAllByRole("button",{name:/other\.pdf/}).length).toBeGreaterThan(0);
    expect(sectionEl.querySelector(".context-count")).toHaveTextContent("1");
  });
  it("keeps rows and shows the error when a same-target reload fails",async()=>{
    const candidates=vi.spyOn(mailClient,"contextCandidates").mockResolvedValue([{threadId:"atlas",accountId:"work@example.com",subject:"Atlas forecast",sentAt:"2026-10-01T10:00:00Z",participants:["alice@example.com"]}]);
    const file:WorkspaceFile={accountId:"work@example.com",messageId:"m1",threadId:"atlas",subject:"Atlas forecast",sentAt:"2026-10-01T10:00:00Z",sender:"alice@example.com",direction:"received",attachment:{id:"part:0.1",filename:"atlas.pdf",mimeType:"application/pdf",size:10},starred:false,availability:"unknown"};
    vi.spyOn(mailClient,"listFiles").mockResolvedValue({files:[file],total:1});
    render(<WorkspaceRelatedContext accountIds={["work@example.com"]} onOpenThread={vi.fn()} target={meeting("atlas","Atlas forecast")} />);
    expect(await screen.findByRole("button",{name:/Atlas forecast/})).toBeInTheDocument();
    expect(await screen.findByRole("region",{name:/Files/})).toBeInTheDocument();
    candidates.mockRejectedValueOnce(new Error("Context unavailable"));
    act(()=>{window.dispatchEvent(new Event("threestrands:files-changed"));});
    expect(await screen.findByRole("alert")).toHaveTextContent("Context unavailable");
    expect(screen.getByRole("button",{name:/Atlas forecast/})).toBeInTheDocument();
    expect(screen.getByRole("region",{name:/Files/})).toBeInTheDocument();
  });
});
