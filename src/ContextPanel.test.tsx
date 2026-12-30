import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { ContextPanel } from "./ContextPanel";
import { mailClient } from "./data/client";
import { formatHistoryDate } from "./contactContext";
import type { Account, ContactActivity, ContactProfile, ContactTimelineItem, MessageTrust, SenderDeliveryPattern, SenderFamiliarity, SenderHistory, ThreadDetail } from "./domain";
import type { SenderActions } from "./SenderSections";
import { expectContextRows } from "./test/contextRows";
import { contactProfile } from "./test/contactProfile";
import { recentEmailKind, withoutReplyPrefix } from "./ContextSections";

vi.mock("./data/client",()=>({mailClient:{getContactProfile:vi.fn(),resolveContactIds:vi.fn(),contactTimeline:vi.fn(),saveContactProfile:vi.fn(),contactActivity:vi.fn(),contactFiles:vi.fn(),senderHistory:vi.fn(),messageTrust:vi.fn(),senderFamiliarity:vi.fn(),confirmSenderDelivery:vi.fn(),forgetSenderDelivery:vi.fn(),fileStars:vi.fn().mockResolvedValue([]),setFileStar:vi.fn().mockResolvedValue(undefined),openAttachment:vi.fn()}}));
vi.mock("./openExternal",()=>({openUrl:vi.fn()}));

const jane:ContactProfile=contactProfile({id:"contact:jane@example.com",displayName:"Jane Doe",company:"Acme",addresses:["jane@example.com"],sentCount:1,receivedCount:1});
const bob:ContactProfile={...jane,id:"contact:bob@example.com",displayName:"Bob Lee",addresses:["bob@example.com"]};
const detail={thread:{id:"thread-1",accountId:"you@example.com",labels:["INBOX"]},messages:[{id:"1",sender:"Jane Doe <jane@example.com>",recipients:["You <you@example.com>","Bob Lee <bob@example.com>"],sentAt:"2026-09-24T00:00:00Z",bodyText:"",bodyHtml:""},{id:"2",sender:"Bob Lee <bob@example.com>",recipients:["You <you@example.com>"],sentAt:"2026-09-25T00:00:00Z",bodyText:"",bodyHtml:""}]} as unknown as ThreadDetail;
const account={email:"you@example.com"} as Account;
const unfamiliar:SenderFamiliarity={sentCount:0,firstSentAt:null,receivedBefore:true,firstReceivedAt:"2026-01-01T00:00:00Z",contactName:null,nameMatches:[],knownDomains:[]};
const noActivity:ContactActivity={sentCount:0,receivedCount:0,threadCount:0,firstAt:null,lastSentAt:null,recentReceivedAt:[]};
const timelineItem=(threadId:string,subject:string):ContactTimelineItem=>({threadId,accountId:"you@example.com",contactEmail:"bob@example.com",subject,snippet:"",sentAt:"2026-09-20T00:00:00Z",labels:[]});

/** The panel has settled on a person once their person sections start loading. */
async function personLoaded(contactId:string){
  await waitFor(()=>expect(mailClient.contactFiles).toHaveBeenLastCalledWith(contactId,50));
}

function renderPanel(overrides:Partial<Parameters<typeof ContextPanel>[0]>={}){
  return render(<ContextPanel detail={detail} accounts={[account]} onOpenThread={vi.fn()} {...overrides}/>);
}

/** The trust section's title, and the one it had when it also listed warnings. */
const TRUST_TITLES=/^(Be careful|Sender checks)$/;

describe("ContextPanel",()=>{
  beforeEach(()=>{
    localStorage.clear();
    vi.mocked(mailClient.contactActivity).mockResolvedValue(noActivity);
    vi.mocked(mailClient.contactFiles).mockResolvedValue({files:[],total:0});
    vi.mocked(mailClient.messageTrust).mockResolvedValue(null);
    vi.mocked(mailClient.senderFamiliarity).mockResolvedValue(unfamiliar);
    vi.mocked(mailClient.resolveContactIds).mockImplementation(async emails=>Object.fromEntries(
      emails.filter(email=>email==="jane@example.com"||email==="bob@example.com")
        .map(email=>[email,`contact:${email}`])));
    // Stars read back what was last written, however the reads and writes interleave.
    const stars=new Set<string>();
    vi.mocked(mailClient.setFileStar).mockImplementation(async(_account,messageId,attachmentId,starred)=>{
      if(starred) stars.add(`${messageId}\n${attachmentId}`); else stars.delete(`${messageId}\n${attachmentId}`);
    });
    vi.mocked(mailClient.fileStars).mockImplementation(async messageIds=>[...stars]
      .map(key=>key.split("\n") as [string,string]).filter(([messageId])=>messageIds.includes(messageId)));
  });
  afterEach(()=>{cleanup();vi.clearAllMocks();vi.restoreAllMocks();});
  it("defaults to the latest external sender and follows a participant picked in the reader",async()=>{
    vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>id===jane.id?jane:bob);
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([]);
    const onOpenContact=vi.fn();
    const {rerender}=renderPanel({onOpenContact});
    await personLoaded(bob.id);
    // The panel opens by naming whom it is about; the reader picks people and keeps the full contact card.
    expect(screen.queryByRole("region",{name:"Contact"})).not.toBeInTheDocument();
    expect(within(screen.getByRole("region",{name:"About Bob Lee"})).getByRole("heading",{name:"Bob Lee"})).toBeInTheDocument();
    expect(screen.queryByRole("group",{name:"Conversation participants"})).not.toBeInTheDocument();
    expect(screen.queryByRole("heading",{name:"Participants"})).not.toBeInTheDocument();
    // The name itself is the contact link now: no separate icon button, and no email tooltip on the name.
    const bobName=screen.getByRole("button",{name:"Bob Lee"});
    expect(screen.queryByRole("button",{name:"Open in Contacts"})).not.toBeInTheDocument();
    expect(screen.getByRole("heading",{name:"Bob Lee"})).not.toHaveAttribute("title");
    fireEvent.mouseEnter(bobName.closest(".address-contact")!);
    expect(await screen.findByRole("group",{name:"Contact card for Bob Lee"})).toBeInTheDocument();
    fireEvent.click(bobName);
    expect(onOpenContact).toHaveBeenLastCalledWith(bob.id);

    rerender(<ContextPanel detail={detail} accounts={[account]} selectedEmail="Jane@Example.com" onOpenThread={vi.fn()} onOpenContact={onOpenContact}/>);
    expect(screen.queryByRole("button",{name:"Open in Contacts"})).not.toBeInTheDocument();
    await personLoaded(jane.id);
    expect(mailClient.resolveContactIds).toHaveBeenCalledWith(["jane@example.com"]);
    expect(await screen.findByRole("heading",{name:"Jane Doe"})).toBeInTheDocument();
    expect(screen.queryByRole("heading",{name:"Bob Lee"})).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button",{name:"Jane Doe"}));
    expect(onOpenContact).toHaveBeenLastCalledWith(jane.id);

    // Someone who is not on this conversation falls back to the latest sender.
    rerender(<ContextPanel detail={detail} accounts={[account]} selectedEmail="stranger@example.com" onOpenThread={vi.fn()}/>);
    await personLoaded(bob.id);
  });

  describe("following the message being read",()=>{
    const partner:ContactProfile={...jane,id:"contact:ana@partner.org",displayName:"Ana Ruiz",addresses:["ana@partner.org"]};
    const thread={thread:{id:"thread-2",accountId:"you@example.com",labels:["INBOX"]},messages:[
      {id:"a",sender:"Ana Ruiz <ana@partner.org>",recipients:["You <you@example.com>","Pat Kim <pat@example.com>"],sentAt:"2026-09-20T00:00:00Z",bodyText:"",bodyHtml:""},
      {id:"b",sender:"You <you@example.com>",recipients:["Lee Ong <lee@vendor.net>"],sentAt:"2026-09-21T00:00:00Z",bodyText:"",bodyHtml:""},
      {id:"c",sender:"Lee Ong <lee@vendor.net>",recipients:["You <you@example.com>"],sentAt:"2026-09-22T00:00:00Z",bodyText:"",bodyHtml:""},
    ]} as unknown as ThreadDetail;
    const panel=(props:Partial<Parameters<typeof ContextPanel>[0]>)=><ContextPanel detail={thread} accounts={[account]} onOpenThread={vi.fn()} {...props}/>;
    beforeEach(()=>{
      vi.mocked(mailClient.resolveContactIds).mockImplementation(async emails=>Object.fromEntries(
        emails.filter(email=>email==="ana@partner.org").map(email=>[email,partner.id])));
      vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>id===partner.id?partner:null);
      vi.mocked(mailClient.contactTimeline).mockResolvedValue([]);
    });

    it("shows the sender of the message being read, or whom the user wrote to",async()=>{
      const onOpenContact=vi.fn();
      const {rerender}=render(panel({readingMessageId:"a",onOpenContact}));
      await personLoaded(partner.id);
      expect(screen.queryByRole("group",{name:"Showing history with"})).not.toBeInTheDocument();

      rerender(panel({readingMessageId:"b",onOpenContact}));
      await personLoaded("derived:lee@vendor.net");
      // Even without a saved contact, the name links to their (derived) contact.
      expect(screen.queryByRole("button",{name:"Open in Contacts"})).not.toBeInTheDocument();
      expect(screen.getByRole("button",{name:"Lee Ong"})).toBeInTheDocument();

      // Without a message being read, the latest outside sender stays the default.
      rerender(panel({readingMessageId:null}));
      await personLoaded("derived:lee@vendor.net");
    });

    it("holds a person picked in a message header until the reader moves to another message",async()=>{
      const {rerender}=render(panel({readingMessageId:"c",selectedEmail:"ana@partner.org"}));
      await personLoaded(partner.id);
      rerender(panel({readingMessageId:"c",selectedEmail:"ana@partner.org"}));
      await personLoaded(partner.id);
      // The reader drops a pick once its message is left, so the panel follows the next message.
      rerender(panel({readingMessageId:"b",selectedEmail:null}));
      await personLoaded("derived:lee@vendor.net");
    });

    it("follows the reader without offering a history person switcher",async()=>{
      const {rerender}=render(panel({readingMessageId:"c"}));
      await personLoaded("derived:lee@vendor.net");
      expect(screen.queryByRole("button",{name:/^Show history with /})).not.toBeInTheDocument();
      expect(screen.queryByRole("list",{name:"Other people"})).not.toBeInTheDocument();
      rerender(panel({readingMessageId:"a"}));
      await personLoaded(partner.id);
    });

    it("leaves Escape handling to the context panel without a history switcher",async()=>{
      const onKeyDown=vi.fn();
      render(panel({readingMessageId:"c",onKeyDown}));
      await personLoaded("derived:lee@vendor.net");
      const context=screen.getByRole("complementary",{name:"Conversation context"});
      context.focus();
      fireEvent.keyDown(context,{key:"Escape"});
      expect(onKeyDown).toHaveBeenCalled();
      expect(context).toHaveFocus();
      expect(screen.queryByRole("list",{name:"Other people"})).not.toBeInTheDocument();
    });
  });

  it("names meeting attendees with a saved contact name even when the message says only a first name",async()=>{
    const andy:ContactProfile={...jane,id:"contact:andy@example.com",displayName:"Andy Example",addresses:["andy@example.com","andy@work.example.com"]};
    const andyDetail={...detail,messages:[
      {...detail.messages[0],sender:"andy <andy@example.com>"},
      {...detail.messages[1],recipients:["You <you@example.com>","A. Example <andy@work.example.com>"]},
    ]} as unknown as ThreadDetail;
    vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>id===andy.id?andy:bob);
    vi.mocked(mailClient.resolveContactIds).mockResolvedValue({"andy@example.com":andy.id,"andy@work.example.com":andy.id,"bob@example.com":bob.id});
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([]);
    const related=vi.fn(()=>null);
    renderPanel({detail:andyDetail,related});
    await waitFor(()=>expect(related).toHaveBeenLastCalledWith(expect.anything(),expect.arrayContaining([
      {email:"andy@example.com",name:"Andy Example"},
      {email:"andy@work.example.com",name:"Andy Example"},
    ])));
  });

  it("names meeting attendees with a mail-derived contact name when the participant has no saved contact",async()=>{
    const derived:ContactProfile={...jane,id:"derived:andy@example.com",displayName:"Andy Example",addresses:["andy@example.com"]};
    const andyDetail={...detail,messages:[
      {...detail.messages[0],sender:"andy <andy@example.com>"},
      detail.messages[1],
    ]} as unknown as ThreadDetail;
    vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>id===derived.id?derived:id===bob.id?bob:null);
    vi.mocked(mailClient.resolveContactIds).mockResolvedValue({"bob@example.com":bob.id});
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([]);
    const related=vi.fn(()=>null);
    const onOpenContact=vi.fn();
    renderPanel({detail:andyDetail,related,onOpenContact,readingMessageId:"1"});
    await waitFor(()=>expect(related).toHaveBeenLastCalledWith(expect.anything(),expect.arrayContaining([{email:"andy@example.com",name:"Andy Example"}])));
    expect(mailClient.getContactProfile).toHaveBeenCalledWith("derived:andy@example.com");
    fireEvent.click(await screen.findByRole("button",{name:"Andy Example"}));
    await waitFor(()=>expect(onOpenContact).toHaveBeenCalledWith(derived.id));
  });

  it("keeps an unquoted comma in a recipient's display name instead of naming them by the suffix",async()=>{
    vi.mocked(mailClient.resolveContactIds).mockResolvedValue({});
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(null);
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([]);
    const related=vi.fn(()=>null);
    renderPanel({related,detail:{thread:detail.thread,messages:[
      {id:"1",sender:"You <you@example.com>",recipients:["Daniel O'Connor, CFA® <dan@wealth.example>","Smith, Pat, PhD <pat@lab.example>"],sentAt:"2026-09-24T00:00:00Z",bodyHtml:""},
    ]} as unknown as ThreadDetail});
    await personLoaded("derived:dan@wealth.example");
    expect(related).toHaveBeenLastCalledWith(expect.anything(),[
      {email:"dan@wealth.example",name:"Daniel O'Connor, CFA®"},
      {email:"pat@lab.example",name:"Smith, Pat, PhD"},
    ]);
  });

  it("keeps per-address names when participant contacts cannot be resolved",async()=>{
    vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>id===jane.id?jane:bob);
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([]);
    vi.mocked(mailClient.resolveContactIds).mockImplementation(async emails=>{
      if(emails.length>1) throw new Error("offline");
      return {"jane@example.com":jane.id,"jane@work.example.com":jane.id,"bob@example.com":bob.id};
    });
    const warn=vi.spyOn(console,"warn").mockImplementation(()=>undefined);
    const error=vi.spyOn(console,"error").mockImplementation(()=>undefined);
    const twoAddresses={...detail,messages:[...detail.messages,{id:"3",sender:"Jane W. <jane@work.example.com>",recipients:["You <you@example.com>"],sentAt:"2026-09-26T00:00:00Z",bodyHtml:""}]} as unknown as ThreadDetail;
    const related=vi.fn(()=>null);
    renderPanel({detail:twoAddresses,related});
    await personLoaded(jane.id);
    await waitFor(()=>expect(warn).toHaveBeenCalledWith("Participant contact lookup failed:",expect.objectContaining({message:"offline"})));
    expect(related).toHaveBeenLastCalledWith(expect.anything(),expect.arrayContaining([
      {email:"bob@example.com",name:"Bob Lee"},
      // Without the lookup, the second address is not merged into Jane's saved contact.
      {email:"jane@work.example.com",name:"Jane W."},
    ]));
    warn.mockRestore();error.mockRestore();
  });

  it("lists recent emails with the participant, excluding the open conversation",async()=>{
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(bob);
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([timelineItem("thread-1","This conversation"),timelineItem("thread-2","Budget review")]);
    const onOpenThread=vi.fn();
    renderPanel({onOpenThread});

    const history=await screen.findByRole("region",{name:"Recent emails"});
    expectContextRows(history);
    expect(within(history).queryByText("This conversation")).not.toBeInTheDocument();
    const row=within(history).getByRole("button",{name:/Budget review/});
    // Every row is with the selected person, so rows leave out their address.
    expect(row).not.toHaveTextContent("bob@example.com");
    expect(row).toHaveTextContent(formatHistoryDate("2026-09-20T00:00:00Z"));
    // Rows that are emails carry the mail glyph, like files carry theirs.
    expect(row.querySelector(".context-row-icon svg.lucide-mail")).not.toBeNull();
    expect(history).not.toHaveTextContent("you@example.com");
    fireEvent.click(within(history).getByRole("button",{name:/Budget review/}));
    expect(onOpenThread).toHaveBeenCalledWith("thread-2");
  });

  it("puts the person, then Find Times, Delegate Work, and the brief in one block at the top while reading",async()=>{
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(bob);
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([]);
    renderPanel({availability:<section aria-label="Availability">times</section>,actions:<section aria-label="Delegate">delegate</section>,assist:<section aria-label="Brief">brief</section>});
    const row=screen.getByRole("region",{name:"Availability"}).parentElement!;
    expect(row).toHaveClass("context-ai-row");
    expect(within(row).getAllByRole("region").map((region)=>region.getAttribute("aria-label"))).toEqual(["About Bob Lee","Availability","Delegate","Brief"]);
    await personLoaded(bob.id);
  });

  it("groups conversation sections above the person sections",async()=>{
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(bob);
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([timelineItem("thread-2","Budget review")]);
    renderPanel({assist:<section aria-label="Brief">brief</section>,related:()=><section aria-label="Conversation tasks">tasks</section>});
    const panel=screen.getByRole("complementary",{name:"Conversation context"});
    await within(panel).findByRole("region",{name:"Recent emails"});
    const regions=within(panel).getAllByRole("region").map((region)=>region.getAttribute("aria-label")??region.textContent?.split(/\d/)[0]?.trim());
    expect(regions).toEqual(["About Bob Lee","Brief","Conversation tasks","Recent emails"]);
  });

  it("uses one heading layout: plain label, then a count badge and actions at the end",async()=>{
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(bob);
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([timelineItem("thread-2","Budget review"),timelineItem("thread-3","Offsite")]);
    renderPanel();
    const history=await screen.findByRole("region",{name:"Recent emails"});
    const header=history.querySelector<HTMLElement>(".context-section-header")!;
    // The person header already says whom the emails are with.
    expect(within(header).getByRole("button",{name:"Recent emails"})).toHaveAttribute("aria-expanded","true");
    expect(header.querySelector("h3 .context-count")).toBeNull();
    expect(header.querySelector("h3 svg:not(.lucide-chevron-down):not(.lucide-chevron-right)")).toBeNull();
    expect(header.querySelector(".context-section-header-actions .context-count")).toHaveTextContent("2");
  });

  it("marks invitation answers and automatic replies, and lists automatic replies after what the person wrote",async()=>{
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(bob);
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([
      {...timelineItem("thread-2","Automatic reply: Budget review"),sentAt:"2026-09-22T00:00:00Z"},
      {...timelineItem("thread-3","Accepted: Offsite planning"),sentAt:"2026-09-21T00:00:00Z"},
      timelineItem("thread-4","Re: Budget review"),
    ]);
    renderPanel();
    const history=await screen.findByRole("region",{name:"Recent emails"});
    expectContextRows(history);
    const rows=[...history.querySelectorAll(".context-row")];
    expect(rows.map((row)=>row.querySelector(".context-row-title")?.textContent)).toEqual(["Accepted: Offsite planning","Budget review","Automatic reply: Budget review"]);
    const firstRow=rows[0];
    const secondRow=rows[1];
    const thirdRow=rows[2];
    if (!firstRow||!secondRow||!thirdRow) throw new Error("expected three context rows");
    expect(firstRow.querySelector(".lucide-calendar-check")).not.toBeNull();
    expect(secondRow.querySelector(".lucide-mail")).not.toBeNull();
    expect(thirdRow).toHaveClass("context-row-automatic");
    expect(thirdRow.querySelector(".lucide-bot")).not.toBeNull();
  });

  it("reads an email's kind only from a subject prefix mail clients write",()=>{
    expect(recentEmailKind("Declined: Standup")).toBe("response");
    expect(recentEmailKind("Tentatively Accepted: Standup")).toBe("response");
    expect(recentEmailKind("Accepted (Tentative): Standup")).toBe("response");
    expect(recentEmailKind("Out of Office: back Monday")).toBe("automatic");
    expect(recentEmailKind("Auto-Reply: Re: Plans")).toBe("automatic");
    // Uncertain subjects stay plain email.
    expect(recentEmailKind("Accepted offer details")).toBe("email");
    expect(recentEmailKind("Re: Accepted: Standup")).toBe("email");
    expect(recentEmailKind("Automatic replies are annoying")).toBe("email");
  });

  it("drops only leading reply and forward markers from a Recent emails subject",()=>{
    expect(withoutReplyPrefix("Re: Budget review")).toBe("Budget review");
    expect(withoutReplyPrefix("RE: FW: Fwd:  Budget review")).toBe("Budget review");
    expect(withoutReplyPrefix("Re[2]: Budget review")).toBe("Budget review");
    // Markers inside the subject, words that only start like one, and a subject that is only a marker stay.
    expect(withoutReplyPrefix("Budget review (Re: Q3)")).toBe("Budget review (Re: Q3)");
    expect(withoutReplyPrefix("Remote work policy")).toBe("Remote work policy");
    expect(withoutReplyPrefix("Re:")).toBe("Re:");
  });

  it("shows a single extra row instead of a Show 1 more link",async()=>{
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(bob);
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([]);
    const file=(index:number)=>({messageId:`m${index}`,threadId:"thread-9",subject:"Report",sentAt:`2026-0${index}-02T15:00:00Z`,attachment:{id:`a${index}`,filename:`Report ${index}.pdf`,mimeType:"application/pdf",size:2048}});
    // DESIGN: 3 rows before Show more; 4 total means 1 extra row, shown directly.
    vi.mocked(mailClient.contactFiles).mockResolvedValue({files:[4,3,2,1].map(file),total:4});
    renderPanel();
    const files=await screen.findByRole("region",{name:"Files"});
    expect(files.querySelectorAll(".context-row")).toHaveLength(4);
    expect(within(files).queryByRole("button",{name:/^Show \d+ more$/})).not.toBeInTheDocument();
  });

  it("decodes HTML entities in recent email snippets",async()=>{
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(bob);
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([{...timelineItem("thread-2","Fund news"),snippet:"Andreessen Horowitz&#39;s update &amp; more"}]);
    renderPanel();
    const history=await screen.findByRole("region",{name:"Recent emails"});
    expect(history).toHaveTextContent("Andreessen Horowitz's update & more");
    expect(history).not.toHaveTextContent("&#39;");
  });

  it("hands related sections the selected person once their contact record is known",async()=>{
    const bobWork={...bob,addresses:["bob@example.com","bob@work.example.com"]};
    vi.mocked(mailClient.resolveContactIds).mockImplementation(async emails=>{
      const owners:Record<string,string>={};
      if(emails.includes("bob@example.com")) owners["bob@example.com"]=bob.id;
      return owners;
    });
    vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>id===bob.id?bobWork:null);
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([]);
    const related=vi.fn(()=>null);
    const {rerender}=renderPanel({related});

    expect(related).toHaveBeenCalledWith(null, expect.arrayContaining([
      {email:"jane@example.com",name:"Jane Doe"},
      {email:"bob@example.com",name:"Bob Lee"},
    ]));
    await waitFor(()=>expect(related).toHaveBeenLastCalledWith(
      {contactId:bob.id,email:"bob@example.com",addresses:["bob@example.com","bob@work.example.com"]},
      expect.arrayContaining([
        {email:"jane@example.com",name:"Jane Doe"},
        {email:"bob@example.com",name:"Bob Lee"},
        {email:"bob@work.example.com",name:"Bob Lee"},
      ]),
    ));

    rerender(<ContextPanel detail={detail} accounts={[account]} selectedEmail="jane@example.com" related={related} onOpenThread={vi.fn()}/>);
    await waitFor(()=>expect(related).toHaveBeenLastCalledWith(
      {contactId:"derived:jane@example.com",email:"jane@example.com",addresses:["jane@example.com"]},
      expect.arrayContaining([
        {email:"jane@example.com",name:"Jane Doe"},
        {email:"bob@example.com",name:"Bob Lee"},
      ]),
    ));
  });

  it("leaves out recent emails when every email with the person is in this conversation",async()=>{
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(bob);
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([timelineItem("thread-1","This conversation")]);
    vi.mocked(mailClient.contactActivity).mockResolvedValue({...noActivity,receivedCount:31,threadCount:1,firstAt:"2024-10-04T15:00:00Z"});
    renderPanel();
    await personLoaded(bob.id);
    await waitFor(()=>expect(mailClient.contactTimeline).toHaveBeenCalled());
    expect(screen.queryByRole("region",{name:"Recent emails"})).not.toBeInTheDocument();
    expect(screen.queryByText(/is in this conversation/)).not.toBeInTheDocument();
  });

  it("lists files the person sent, opens them, and shows the email they came on",async()=>{
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(bob);
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([]);
    const file=(index:number)=>({messageId:`m${index}`,threadId:index===1?"thread-1":"thread-9",subject:"Report",sentAt:`2026-0${index}-02T15:00:00Z`,attachment:{id:`a${index}`,filename:`Report ${index}.pdf`,mimeType:"application/pdf",size:2048}});
    vi.mocked(mailClient.contactFiles).mockResolvedValue({files:[file(7),file(6),file(5),file(4),file(3),file(2),file(1)],total:30});
    vi.mocked(mailClient.openAttachment).mockResolvedValue();
    const onShowMessage=vi.fn();
    renderPanel({onShowMessage});

    const files=await screen.findByRole("region",{name:"Files"});
    expectContextRows(files);
    // DESIGN: 3 rows before Show more — first 3 (7,6,5) visible, 4 hidden. Use Report 5 which is visible.
    const reportActions=within(files).getByRole("button",{name:"Star Report 5.pdf"}).closest(".context-row-action")!;
    expect([...reportActions.querySelectorAll("button")].map((button)=>button.getAttribute("aria-label"))).toEqual(["Show the email with Report 5.pdf","Star Report 5.pdf"]);
    // Contact files carry no account; the star names none and the backend uses the message's own.
    fireEvent.click(within(files).getByRole("button",{name:"Star Report 5.pdf"}));
    await waitFor(()=>expect(mailClient.setFileStar).toHaveBeenCalledWith(undefined,"m5","a5",true));
    expect(await within(files).findByRole("button",{name:"Unstar Report 5.pdf"})).toBeInTheDocument();
    // A PDF shows the document icon, not a generic file.
    expect(files.querySelector(".context-row-icon [data-attachment-kind]")).toHaveAttribute("data-attachment-kind","document");
    expect(mailClient.contactFiles).toHaveBeenCalledWith(bob.id,50);
    expect(files).toHaveTextContent("30");
    expect(files).toHaveTextContent("Newest 7 of 30");
    expect(within(files).queryByRole("button",{name:/^Report 1\.pdf/})).not.toBeInTheDocument();
    fireEvent.click(within(files).getByRole("button",{name:"Show 4 more"}));
    fireEvent.click(within(files).getByRole("button",{name:/^Report 1\.pdf/}));
    expect(mailClient.openAttachment).toHaveBeenCalledWith("m1","a1");
    fireEvent.click(within(files).getByRole("button",{name:"Show the email with Report 5.pdf"}));
    expect(onShowMessage).toHaveBeenCalledWith("thread-9","m5");
  });

  it("names a person's invitation files by their meeting",async()=>{
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(bob);
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([]);
    vi.mocked(mailClient.contactFiles).mockResolvedValue({files:[
      {messageId:"m1",threadId:"t1",subject:"Updated invitation: Budget review @ Mon Oct 20, 2026 2pm",sentAt:"2026-10-02T15:00:00Z",attachment:{id:"a1",filename:"invite.ics",mimeType:"application/ics",size:2048}},
      {messageId:"m2",threadId:"t2",subject:"Budget review",sentAt:"2026-10-01T15:00:00Z",attachment:{id:"a2",filename:"Budget.xlsx",mimeType:"application/vnd.ms-excel",size:2048}},
    ],total:2});
    renderPanel();
    const files=await screen.findByRole("region",{name:"Files"});
    expect(within(files).getByRole("button",{name:/^Budget reviewOct/})).toBeInTheDocument();
    expect(within(files).queryByRole("button",{name:/^invite\.ics/})).not.toBeInTheDocument();
    expect(within(files).getByRole("button",{name:"Show the email with invite.ics"})).toBeInTheDocument();
    expect(within(files).getByRole("button",{name:/^Budget\.xlsx/})).toBeInTheDocument();
  });

  it("outlines all replies newest first without a filter or date range",async()=>{
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(bob);
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([]);
    const longDetail={thread:detail.thread,messages:Array.from({length:8},(_,index)=>({
      id:`m${index}`,
      sender:index%3===2?"You <you@example.com>":"Bob Lee <bob@example.com>",
      recipients:[index%3===2?"Bob Lee <bob@example.com>":"You <you@example.com>"],
      sentAt:`2026-0${index+1}-05T15:00:00Z`,
      bodyText:`Message number ${index}`,
      bodyHtml:"",
    }))} as unknown as ThreadDetail;
    const onShowMessage=vi.fn();
    renderPanel({detail:longDetail,onShowMessage});

    const outline=await screen.findByRole("region",{name:"This thread"});
    expectContextRows(outline);
    expect(outline.querySelector(".context-section-header .context-count")).toHaveTextContent("8");
    expect(outline.querySelector(".context-section-note")).not.toBeInTheDocument();
    expect(within(outline).queryByRole("group",{name:"Thread outline filter"})).not.toBeInTheDocument();
    expect(within(outline).queryByRole("button",{name:"All"})).not.toBeInTheDocument();
    expect(within(outline).queryByRole("button",{name:/Your replies/})).not.toBeInTheDocument();
    for (const row of outline.querySelectorAll(".context-row")) expect(row.querySelector(".context-row-icon svg.lucide-mail")).not.toBeNull();
    const rows=()=>within(outline).getAllByRole("button",{name:/Message number/});
    // DESIGN: 3 rows before Show more.
    expect(rows().map((row)=>row.textContent)).toEqual([7,6,5].map(index=>expect.stringContaining(`Message number ${index}`)));
    fireEvent.click(within(outline).getByRole("button",{name:"Show 5 more"}));
    expect(rows().map((row)=>row.textContent)).toEqual([7,6,5,4,3,2,1,0].map(index=>expect.stringContaining(`Message number ${index}`)));
    expect(rows()[2]).toHaveTextContent(/^You/);
    expect(rows()[3]).toHaveTextContent(/^Bob Lee/);
    expect(rows()[5]).toHaveTextContent(/^You/);
    expect(rows()[7]).toHaveTextContent(/^Bob Lee/);
    const thirdMessage=longDetail.messages[2];
    if (!thirdMessage) throw new Error("expected a third message");
    const sixthRow=rows()[5];
    if (!sixthRow) throw new Error("expected a sixth row");
    expect(sixthRow).toHaveTextContent(formatHistoryDate(thirdMessage.sentAt));
    fireEvent.click(sixthRow);
    expect(onShowMessage).toHaveBeenCalledWith("thread-1","m2");
    fireEvent.click(within(outline).getByRole("button",{name:"Show fewer"}));
    expect(rows()).toHaveLength(3);
    cleanup();

    renderPanel();
    await personLoaded(bob.id);
    expect(screen.queryByRole("region",{name:"This thread"})).not.toBeInTheDocument();
  });

  it("remembers a collapsed section on this device",async()=>{
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(bob);
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([timelineItem("thread-2","Budget review")]);
    renderPanel();
    const history=await screen.findByRole("region",{name:"Recent emails"});
    const toggle=within(history).getByRole("button",{name:/^Recent emails/});
    expect(toggle).toHaveAttribute("aria-expanded","true");
    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded","false");
    expect(within(history).queryByRole("button",{name:/Budget review/})).not.toBeInTheDocument();
    cleanup();

    renderPanel();
    const remembered=await screen.findByRole("region",{name:"Recent emails"});
    expect(within(remembered).getByRole("button",{name:/^Recent emails/})).toHaveAttribute("aria-expanded","false");
    fireEvent.click(within(remembered).getByRole("button",{name:/^Recent emails/}));
    expect(within(remembered).getByRole("button",{name:/Budget review/})).toBeVisible();
    expect(localStorage.getItem("threestrands.contextPanel.collapsedSections")).toBe("[]");
  });

  describe("while replying",()=>{
    const carol:ContactProfile={...jane,id:"contact:carol@example.com",displayName:"Carol Ng",role:"Buyer",notes:"Prefers mornings",addresses:["carol@example.com"]};
    const toBob={email:"bob@example.com",name:"Bob Lee"};
    const ccCarol={email:"carol@example.com",name:null};
    const reply=(recipients:{email:string;name:string|null}[],extra:Partial<NonNullable<Parameters<typeof ContextPanel>[0]["reply"]>>={})=>({recipients,...extra});
    beforeEach(()=>{
      vi.mocked(mailClient.resolveContactIds).mockImplementation(async emails=>Object.fromEntries(
        emails.filter(email=>["jane@example.com","bob@example.com","carol@example.com"].includes(email)).map(email=>[email,`contact:${email}`])));
      vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>({[jane.id]:jane,[bob.id]:bob,[carol.id]:carol})[id]??null);
      vi.mocked(mailClient.contactTimeline).mockResolvedValue([]);
      vi.mocked(mailClient.contactActivity).mockResolvedValue({...noActivity,sentCount:3,receivedCount:4,threadCount:2});
    });

    it("follows recipients selected in the reader without a history switcher",async()=>{
      const {rerender}=renderPanel({selectedEmail:null,reply:reply([toBob,ccCarol])});
      const panel=screen.getByRole("complementary",{name:"Conversation context"});
      expect(await within(panel).findByRole("region",{name:"About Bob Lee"})).toBeInTheDocument();
      await personLoaded(bob.id);
      expect(mailClient.contactActivity).not.toHaveBeenCalled();
      expect(within(panel).queryByRole("group",{name:"Showing history with"})).not.toBeInTheDocument();
      rerender(<ContextPanel detail={detail} accounts={[account]} selectedEmail="carol@example.com" reply={reply([toBob,ccCarol])} onOpenThread={vi.fn()}/>);
      const card=await within(panel).findByRole("region",{name:"About Carol Ng"});
      expect(card).toHaveTextContent("Buyer");
      expect(card).toHaveTextContent("Prefers mornings");
      expect(within(card).getByText("Buyer · Acme")).toHaveAttribute("title","Buyer · Acme");
      expect(within(card).getByText("Prefers mornings")).toHaveAttribute("title","Prefers mornings");
      await personLoaded(carol.id);
    });

    it("follows recipients the reply gains or loses, not the conversation's participants",async()=>{
      const {rerender}=renderPanel({reply:reply([toBob])});
      await personLoaded(bob.id);
      expect(screen.queryByRole("group",{name:"Showing history with"})).not.toBeInTheDocument();
      rerender(<ContextPanel detail={detail} accounts={[account]} reply={reply([ccCarol])} onOpenThread={vi.fn()}/>);
      await personLoaded(carol.id);
      rerender(<ContextPanel detail={detail} accounts={[account]} reply={reply([toBob])} onOpenThread={vi.fn()}/>);
      await personLoaded(bob.id);
      rerender(<ContextPanel detail={detail} accounts={[account]} reply={reply([])} onOpenThread={vi.fn()}/>);
      expect(await screen.findByText("Add a recipient to see your history with them.")).toBeInTheDocument();
      expect(screen.queryByRole("region",{name:/^About /})).not.toBeInTheDocument();
    });

    it("selects a recipient picked in the reader and ignores a pick who is not on the reply",async()=>{
      const {rerender}=renderPanel({selectedEmail:"jane@example.com",reply:reply([toBob,ccCarol])});
      await personLoaded(bob.id);
      expect(screen.queryByRole("region",{name:"About Jane Doe"})).not.toBeInTheDocument();

      rerender(<ContextPanel detail={detail} accounts={[account]} selectedEmail="Carol@Example.com" reply={reply([toBob,ccCarol])} onOpenThread={vi.fn()}/>);
      expect(await screen.findByRole("region",{name:"About Carol Ng"})).toBeInTheDocument();
      await personLoaded(carol.id);
    });

    it("puts the checks first, then the recipient with availability, and the person sections below the conversation's",async()=>{
      vi.mocked(mailClient.contactTimeline).mockResolvedValue([timelineItem("thread-2","Budget review")]);
      renderPanel({
        reply:reply([toBob],{
          checks:<section aria-label="Before you send">checks</section>,
        }),
        availability:<section aria-label="Availability">times</section>,
        assist:<section aria-label="Brief">brief</section>,
        related:()=><section aria-label="Conversation tasks">tasks</section>,
      });
      const panel=screen.getByRole("complementary",{name:"Conversation context"});
      await within(panel).findByRole("region",{name:"Recent emails"});
      await within(panel).findByRole("region",{name:"About Bob Lee"});
      const regions=within(panel).getAllByRole("region").map((region)=>region.getAttribute("aria-label")??region.textContent?.split(/\d/)[0]?.trim());
      expect(regions).toEqual(["Before you send","About Bob Lee","Availability","Brief","Conversation tasks","Recent emails"]);
      // The brief stays open below the recipient rather than collapsing while replying.
      expect(within(panel).getByRole("region",{name:"Brief"})).toBeVisible();
    });

    it("names the reply's recipients as meeting attendees",async()=>{
      const related=vi.fn(()=>null);
      renderPanel({reply:reply([toBob,ccCarol]),related});
      await waitFor(()=>expect(related).toHaveBeenLastCalledWith(expect.anything(),expect.arrayContaining([
        {email:"carol@example.com",name:"carol@example.com"},
        {email:"bob@example.com",name:"Bob Lee"},
      ])));
    });

    it("names the person read, and leaves the recipient prompt and the activity lookup out while reading",async()=>{
      renderPanel();
      await personLoaded(bob.id);
      expect(screen.getAllByRole("region",{name:/^About /}).map((region)=>region.getAttribute("aria-label"))).toEqual(["About Bob Lee"]);
      expect(screen.queryByText("Add a recipient to see your history with them.")).not.toBeInTheDocument();
      expect(mailClient.contactActivity).not.toHaveBeenCalled();
    });
  });
  describe("bulk mail",()=>{
    const news="news@launch.example";
    const newsDetail=(overrides:{labels?:string[];unsubscribe?:boolean}={})=>({
      thread:{id:"news-3",accountId:"you@example.com",labels:overrides.labels??["INBOX"]},
      messages:[{id:"n3",sender:`Launch News <${news}>`,recipients:["You <you@example.com>"],sentAt:"2026-10-07T09:00:00Z",
        bodyText:"",bodyHtml:'<a href="https://launch.example/post">Read</a>',
        unsubscribe:overrides.unsubscribe===false?null:{methods:["oneClick"],listId:null}}],
    }) as unknown as ThreadDetail;
    const history:SenderHistory={receivedCount:4,readCount:1,firstAt:"2026-06-02T09:00:00Z",lastSentAt:null,
      recentReceivedAt:[],inboxThreadIds:["news-3","news-2","news-1"],
      threads:[{threadId:"news-3",subject:"This week",snippet:"",sentAt:"2026-10-07T09:00:00Z"},{threadId:"news-2",subject:"Last week",snippet:"Recap",sentAt:"2026-09-30T09:00:00Z"}]};
    const verified:MessageTrust={fromDomain:"launch.example",authentication:{spf:null,dkim:"pass",dmarc:"pass",dkimDomains:["launch.example"],spfDomains:[],dkimAligned:true},replyTo:null,smime:null};
    const actions=(overrides:Partial<SenderActions>={}):SenderActions=>({splits:[],rules:[],onUnsubscribe:vi.fn(),onArchiveThreads:vi.fn(),onNewSplit:vi.fn(),onMute:vi.fn(),onUnmute:vi.fn(),...overrides});
    beforeEach(()=>{
      vi.mocked(mailClient.getContactProfile).mockResolvedValue(null);
      vi.mocked(mailClient.contactTimeline).mockResolvedValue([]);
      vi.mocked(mailClient.senderHistory).mockResolvedValue(history);
      vi.mocked(mailClient.messageTrust).mockResolvedValue(verified);
    });

    it("leaves Find Times out while reading bulk mail but keeps the brief, and offers it in a reply",async()=>{
      const props={detail:newsDetail(),availability:<section aria-label="Availability">times</section>,assist:<section aria-label="Brief">brief</section>};
      const {rerender}=renderPanel(props);
      const row=screen.getByRole("region",{name:"Brief"}).parentElement!;
      expect(row).toHaveClass("context-ai-row");
      expect(within(row).queryByRole("region",{name:"Availability"})).not.toBeInTheDocument();
      await personLoaded(`derived:${news}`);
      rerender(<ContextPanel accounts={[account]} onOpenThread={vi.fn()} {...props} hasProposedTimes />);
      expect(within(row).getByRole("region",{name:"Availability"})).toBeInTheDocument();
      rerender(<ContextPanel accounts={[account]} onOpenThread={vi.fn()} {...props} reply={{recipients:[{email:news,name:null}]}}/>);
      expect(within(row).getByRole("region",{name:"Availability"})).toBeInTheDocument();
    });

    function openSenderActions(section:HTMLElement){
      fireEvent.click(within(section).getByRole("button",{name:"Sender actions"}));
      return within(section).getByRole("menu",{name:"Sender actions"});
    }

    it("lists the sender's mail in Recent emails with sender actions in the header",async()=>{
      const sender=actions();
      renderPanel({detail:newsDetail(),sender,assist:<section aria-label="Brief">brief</section>,related:()=><section aria-label="Conversation tasks">tasks</section>});
      const panel=screen.getByRole("complementary",{name:"Conversation context"});
      const from=await within(panel).findByRole("region",{name:"Recent emails"});
      await within(panel).findByRole("region",{name:"Sender checks"});
      const regions=within(panel).getAllByRole("region").map((region)=>region.getAttribute("aria-label")??region.textContent?.split(/\d/)[0]?.trim());
      expect(regions).toEqual(["About Launch News","Brief","Conversation tasks","Sender checks","Recent emails"]);
      expect(mailClient.senderHistory).toHaveBeenCalledWith("you@example.com",news,20);
      // One simple card: no separate sender card or statistics line.
      expect(within(panel).queryByRole("region",{name:/^From /})).not.toBeInTheDocument();
      expect(from.querySelector(".context-section-note")).toBeNull();
      // The open conversation is not listed again under its own sender.
      expectContextRows(from);
      expect([...from.querySelectorAll(".context-row-title")].map((title)=>title.textContent)).toEqual(["Last week"]);
      const trigger=within(from.querySelector("header")!).getByRole("button",{name:"Sender actions"});
      expect(trigger).toHaveAttribute("aria-expanded","false");
      expect(within(from).queryByRole("menu")).not.toBeInTheDocument();
      fireEvent.keyDown(trigger,{key:"ArrowDown"});
      const archive=within(from).getByRole("menuitem",{name:"Archive 3 conversations in Inbox"});
      expect(archive).toHaveFocus();
      fireEvent.keyDown(archive,{key:"Escape"});
      expect(trigger).toHaveFocus();
      expect(within(from).queryByRole("menu")).not.toBeInTheDocument();

      fireEvent.click(within(openSenderActions(from)).getByRole("menuitem",{name:"Unsubscribe"}));
      expect(sender.onUnsubscribe).toHaveBeenCalled();
      fireEvent.click(within(openSenderActions(from)).getByRole("menuitem",{name:"New Split…"}));
      expect(sender.onNewSplit).toHaveBeenCalledWith({accountId:"you@example.com",email:news,name:"Launch News"});
      fireEvent.click(within(openSenderActions(from)).getByRole("menuitem",{name:"Archive 3 conversations in Inbox"}));
      expect(sender.onArchiveThreads).toHaveBeenCalledWith(["news-3","news-2","news-1"]);
      expect(within(openSenderActions(from)).queryByRole("menuitem",{name:/^Archive/})).not.toBeInTheDocument();
    });

    it("expands and collapses email history from its own footer",async()=>{
      vi.mocked(mailClient.senderHistory).mockResolvedValue({
        ...history,
        threads:Array.from({length:5},(_,index)=>({
          threadId:`past-${index}`,subject:`Earlier issue ${index}`,snippet:"Newsletter recap",sentAt:`2026-09-0${5-index}T09:00:00Z`,
        })),
      });
      const onOpenThread=vi.fn();
      renderPanel({detail:newsDetail(),sender:actions(),onOpenThread});
      const historySection=await screen.findByRole("region",{name:"Recent emails"});
      expectContextRows(historySection);
      const section=within(historySection);
      const more=section.getByRole("button",{name:"Show 2 more emails"});
      expect(more).toHaveAttribute("aria-expanded","false");
      expect(section.queryByRole("button",{name:/Earlier issue 4/})).not.toBeInTheDocument();
      fireEvent.click(more);
      const fewer=section.getByRole("button",{name:"Show fewer emails"});
      expect(fewer).toBe(more);
      expect(fewer).toHaveAttribute("aria-expanded","true");
      fireEvent.click(section.getByRole("button",{name:/Earlier issue 4/}));
      expect(onOpenThread).toHaveBeenCalledWith("past-4");
      fireEvent.click(fewer);
      expect(section.queryByRole("button",{name:/Earlier issue 4/})).not.toBeInTheDocument();
    });

    it("treats the Updates or Promotions category as bulk mail without an unsubscribe option",async()=>{
      for(const label of ["CATEGORY_UPDATES","CATEGORY_PROMOTIONS"]){
        renderPanel({detail:newsDetail({labels:["INBOX",label],unsubscribe:false}),sender:actions({onUnsubscribe:undefined})});
        const from=await screen.findByRole("region",{name:"Recent emails"});
        const menu=within(openSenderActions(from));
        expect(menu.getByRole("menuitem",{name:"Mute…"})).toBeInTheDocument();
        expect(menu.queryByRole("menuitem",{name:"Unsubscribe"})).not.toBeInTheDocument();
        cleanup();
      }
    });

    it("names the split that already takes the sender's mail instead of offering a new one",async()=>{
      const split={id:"s",name:"Launch",matchKind:"domain" as const,matchValue:"launch.example",sortOrder:0,createdAt:"",accountId:"you@example.com"};
      renderPanel({detail:newsDetail(),sender:actions({splits:[split]})});
      const from=await screen.findByRole("region",{name:"Recent emails"});
      expect(from).toHaveTextContent("Sorted into Launch");
      expect(within(openSenderActions(from)).queryByRole("menuitem",{name:"New Split…"})).not.toBeInTheDocument();
    });

    it("offers Mute with the Inbox conversations to archive, and Unmute once muted",async()=>{
      const sender=actions();
      renderPanel({detail:newsDetail(),sender});
      const from=await screen.findByRole("region",{name:"Recent emails"});
      fireEvent.click(within(openSenderActions(from)).getByRole("menuitem",{name:"Mute…"}));
      expect(sender.onMute).toHaveBeenCalledWith({accountId:"you@example.com",email:news,name:"Launch News"},["news-3","news-2","news-1"]);
      cleanup();

      const rule={id:"r",accountId:"you@example.com",matchKind:"domain" as const,matchValue:"launch.example",action:"mute" as const,createdAt:"2026-10-01T00:00:00Z"};
      const muted=actions({rules:[rule]});
      renderPanel({detail:newsDetail(),sender:muted});
      const mutedSection=await screen.findByRole("region",{name:"Recent emails"});
      expect(within(mutedSection).getByText("Muted")).toHaveAttribute("title","Muted, with everyone at launch.example");
      const menu=within(openSenderActions(mutedSection));
      expect(menu.queryByRole("menuitem",{name:"Mute…"})).not.toBeInTheDocument();
      fireEvent.click(menu.getByRole("menuitem",{name:"Unmute"}));
      expect(muted.onUnmute).toHaveBeenCalledWith(rule);
    });

    it("merges the person's conversations with the sender's mail, newest first, without repeats",async()=>{
      vi.mocked(mailClient.contactTimeline).mockResolvedValue([
        {threadId:"news-2",accountId:"you@example.com",contactEmail:news,subject:"Last week",snippet:"Recap",sentAt:"2026-09-30T09:00:00Z",labels:[]},
        {threadId:"order-1",accountId:"you@example.com",contactEmail:news,subject:"Your order shipped",snippet:"",sentAt:"2026-10-01T09:00:00Z",labels:[]},
        {threadId:"survey-1",accountId:"you@example.com",contactEmail:news,subject:"Feedback",snippet:"",sentAt:"2026-08-01T09:00:00Z",labels:[]},
      ]);
      renderPanel({detail:newsDetail(),sender:actions()});
      const recent=await screen.findByRole("region",{name:"Recent emails"});
      await waitFor(()=>expect([...recent.querySelectorAll(".context-row-title")].map((title)=>title.textContent)).toEqual(["Your order shipped","Last week","Feedback"]));
      expect(screen.getAllByRole("region",{name:"Recent emails"})).toHaveLength(1);
      expectContextRows(recent);
    });

    it("keeps the decisions when the sender's history cannot be read",async()=>{
      vi.mocked(mailClient.senderHistory).mockRejectedValue(new Error("offline"));
      const sender=actions();
      renderPanel({detail:newsDetail(),sender});
      const recent=await screen.findByRole("region",{name:"Recent emails"});
      const menu=within(openSenderActions(recent));
      expect(menu.queryByRole("menuitem",{name:/^Archive/})).not.toBeInTheDocument();
      fireEvent.click(menu.getByRole("menuitem",{name:"Mute…"}));
      expect(sender.onMute).toHaveBeenCalledWith({accountId:"you@example.com",email:news,name:"Launch News"},[]);
    });

    it("leaves the sender section out of personal mail, and leaves warnings to the reader",async()=>{
      vi.mocked(mailClient.getContactProfile).mockResolvedValue(bob);
      renderPanel({sender:actions()});
      await personLoaded(bob.id);
      await waitFor(()=>expect(mailClient.messageTrust).toHaveBeenCalledWith("2"));
      expect(screen.queryByRole("region",{name:TRUST_TITLES})).not.toBeInTheDocument();
      expect(screen.queryByRole("button",{name:"Sender actions"})).not.toBeInTheDocument();
      expect(mailClient.senderHistory).not.toHaveBeenCalled();
      cleanup();

      vi.mocked(mailClient.messageTrust).mockResolvedValue({...verified,fromDomain:"example.com",replyTo:"desk@elsewhere.example"});
      renderPanel({sender:actions()});
      await waitFor(()=>expect(mailClient.senderFamiliarity).toHaveBeenCalled());
      await act(async()=>{});
      expect(screen.queryByRole("region",{name:TRUST_TITLES})).not.toBeInTheDocument();
      expect(screen.queryByText("Replies go elsewhere")).not.toBeInTheDocument();
    });

    it("retains a place to forget a confirmed request, and hands the warning back to the reader when forgotten",async()=>{
      const pattern:SenderDeliveryPattern={id:"feedback-1",senderEmail:"bob@example.com",replyTo:"requester@customer.example",linkOrigins:[],authenticated:true,sourceMessageId:"2",confirmedAt: new Date(Date.now() - 86_400_000).toISOString()};
      let patterns:SenderDeliveryPattern[]=[pattern];
      vi.mocked(mailClient.messageTrust).mockResolvedValue({...verified,fromDomain:"example.com",replyTo:pattern.replyTo});
      vi.mocked(mailClient.senderFamiliarity).mockImplementation(async()=>({...unfamiliar,deliveryPatterns:patterns}));
      vi.mocked(mailClient.forgetSenderDelivery).mockImplementation(async()=>{patterns=[];});
      renderPanel();
      const checks=await screen.findByRole("region",{name:"Sender checks"});
      expect(checks).toHaveTextContent("You confirmed this email is legitimate");
      expect(checks).toHaveTextContent("Includes replies to requester@customer.example.");
      expect(checks).toHaveTextContent("Authentication failures and suspicious links still warn.");
      fireEvent.click(within(checks).getByRole("button",{name:"Forget Confirmation"}));
      await waitFor(()=>expect(screen.queryByRole("region",{name:TRUST_TITLES})).not.toBeInTheDocument());
      expect(mailClient.forgetSenderDelivery).toHaveBeenCalledWith("feedback-1");
    });

    it("keeps sender feedback available for a quiet request using an established customer's Reply-To",async()=>{
      vi.mocked(mailClient.messageTrust).mockResolvedValue({...verified,fromDomain:"example.com",replyTo:"requester@customer.example"});
      vi.mocked(mailClient.senderFamiliarity).mockResolvedValue({...unfamiliar,knownDomains:["customer.example"],deliveryPatterns:[]});
      renderPanel();
      const trust=await screen.findByRole("region",{name:"Sender checks"});
      expect(within(trust).getByRole("button",{name:"Trust This Address for This Account"})).toBeVisible();
    });

    it("leaves a warning, its link, and its details to the reader",async()=>{
      vi.mocked(mailClient.getContactProfile).mockResolvedValue(bob);
      vi.mocked(mailClient.messageTrust).mockResolvedValue({...verified,fromDomain:"example.com"});
      vi.mocked(mailClient.senderFamiliarity).mockResolvedValue({...unfamiliar,knownDomains:["partner.example"]});
      renderPanel({detail:{...detail,messages:[detail.messages[0],{...detail.messages[1],bodyHtml:'<p>Please <a href="https://partnr.example/pay">pay the invoice</a>.</p>'}]} as unknown as ThreadDetail});
      await personLoaded(bob.id);
      await waitFor(()=>expect(mailClient.senderFamiliarity).toHaveBeenCalledWith("2","bob@example.com","Bob Lee"));
      await act(async()=>{});
      expect(screen.queryByRole("region",{name:TRUST_TITLES})).not.toBeInTheDocument();
      expect(screen.queryByText("Link looks like partner.example")).not.toBeInTheDocument();
    });

    it("leaves a verified sender the user writes to to the reader's shield, in personal and bulk mail",async()=>{
      vi.mocked(mailClient.getContactProfile).mockResolvedValue(bob);
      vi.mocked(mailClient.messageTrust).mockResolvedValue({...verified,fromDomain:"example.com"});
      vi.mocked(mailClient.senderFamiliarity).mockResolvedValue({...unfamiliar,sentCount:3,firstSentAt:"2025-02-10T00:00:00Z",knownDomains:["example.com"]});
      renderPanel();
      await personLoaded(bob.id);
      await waitFor(()=>expect(mailClient.senderFamiliarity).toHaveBeenCalled());
      expect(screen.queryByRole("region",{name:TRUST_TITLES})).not.toBeInTheDocument();
      expect(screen.queryByText("Known sender")).not.toBeInTheDocument();

      cleanup();
      vi.mocked(mailClient.messageTrust).mockResolvedValue(verified);
      renderPanel({detail:newsDetail()});
      await waitFor(()=>expect(mailClient.messageTrust).toHaveBeenCalledWith("n3"));
      await act(async()=>{});
      expect(screen.queryByRole("region",{name:TRUST_TITLES})).not.toBeInTheDocument();
    });

    it("leaves the trust section out of personal mail from a stranger with nothing to warn about",async()=>{
      vi.mocked(mailClient.getContactProfile).mockResolvedValue(bob);
      vi.mocked(mailClient.messageTrust).mockResolvedValue({...verified,fromDomain:"example.com"});
      vi.mocked(mailClient.senderFamiliarity).mockResolvedValue({...unfamiliar,receivedBefore:false,firstReceivedAt:null});
      renderPanel();
      await personLoaded(bob.id);
      await waitFor(()=>expect(mailClient.senderFamiliarity).toHaveBeenCalled());
      expect(screen.queryByRole("region",{name:TRUST_TITLES})).not.toBeInTheDocument();
    });
  });

  describe("Mail Header Backdrop", () => {
    it("renders the gradient-only backdrop in .context-ai-row when All Workspaces is set and marks dark sky at night", async () => {
      vi.useFakeTimers({ shouldAdvanceTime: true });
      try {
        vi.setSystemTime(new Date(2026, 10, 17, 22, 0));
        localStorage.setItem("threestrands.today.backdrop", "all");
        vi.mocked(mailClient.getContactProfile).mockResolvedValue(bob);
        vi.mocked(mailClient.contactTimeline).mockResolvedValue([]);
        const { container } = renderPanel();
        const row = container.querySelector(".context-ai-row")!;
        expect(row).toHaveAttribute("data-sky", "dark");
        const backdrop = row.querySelector(":scope > .today-backdrop");
        expect(backdrop).toHaveClass("today-backdrop-gradient");
        expect(backdrop).toHaveAttribute("data-scene", "mail");
        expect(backdrop?.querySelector("svg")).toBeNull();
        expect(container.querySelector(".mail-context-panel")).not.toBeNull();
        await personLoaded(bob.id);
      } finally {
        vi.useRealTimers();
      }
    });

    it("renders a sky cap when no conversation is open and omits the backdrop for off or today scopes", () => {
      localStorage.setItem("threestrands.today.backdrop", "all");
      const { container, rerender } = render(<ContextPanel detail={null} accounts={[account]} onOpenThread={vi.fn()} />);
      const cap = container.querySelector(".context-panel-sky-cap");
      expect(cap).not.toBeNull();
      expect(cap?.querySelector(".today-backdrop")).toHaveClass("today-backdrop-gradient");
      expect(cap?.querySelector("svg")).toBeNull();

      localStorage.setItem("threestrands.today.backdrop", "today");
      rerender(<ContextPanel detail={detail} accounts={[account]} onOpenThread={vi.fn()} />);
      expect(container.querySelector(".today-backdrop")).toBeNull();

      localStorage.setItem("threestrands.today.backdrop", "off");
      rerender(<ContextPanel detail={null} accounts={[account]} onOpenThread={vi.fn()} />);
      expect(container.querySelector(".context-panel-sky-cap")).toBeNull();
    });

    it("renders the sky cap and no idle content while loading, with or without the backdrop", () => {
      localStorage.setItem("threestrands.today.backdrop", "off");
      const { container, rerender } = render(<ContextPanel detail={null} loading accounts={[account]} idle={<p>Idle content</p>} onOpenThread={vi.fn()} />);
      const cap = container.querySelector(".context-panel-sky-cap");
      expect(cap).not.toBeNull();
      expect(cap?.querySelector(".today-backdrop")).toBeNull();
      expect(container).not.toHaveTextContent("Idle content");

      localStorage.setItem("threestrands.today.backdrop", "all");
      rerender(<ContextPanel detail={null} loading accounts={[account]} idle={<p>Idle content</p>} onOpenThread={vi.fn()} />);
      expect(container.querySelector(".context-panel-sky-cap")).not.toBeNull();
      expect(container.querySelector(".context-panel-sky-cap .today-backdrop")).toHaveClass("today-backdrop-gradient");
      expect(container.querySelector(".context-panel-sky-cap .today-backdrop svg")).toBeNull();
      expect(container).not.toHaveTextContent("Idle content");

      rerender(<ContextPanel detail={null} accounts={[account]} idle={<p>Idle content</p>} onOpenThread={vi.fn()} />);
      expect(container).toHaveTextContent("Idle content");
    });
  });
});
