import { todayThread } from "./test/todayMail";
import { threadTask } from "./test/appHarness";
import { installTestShortcuts } from "./test/commandContext";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ContactGroup, ContactProfile } from "./domain";
import { ContactsWorkspace, resetStashedEditForTests } from "./ContactsWorkspace";
import { runWorkspaceCommand } from "./workspaceCommands";
import { mailClient } from "./data/client";
import { clearAiApiKey, setAiApiKey } from "./aiSettings";
import { favoriteContact, field, jane, newerContact, resetContactsMailClientMocks } from "./test/contactsWorkspaceHarness";

vi.mock("./data/client",()=>({mailClient:{rankContactGroupCandidates:vi.fn().mockResolvedValue([]),searchEventLocations:vi.fn().mockResolvedValue([]),listContactProfiles:vi.fn(),getContactProfile:vi.fn(),saveContactProfile:vi.fn(),deleteContactProfile:vi.fn(),contactTimeline:vi.fn(),contactGroupTimeline:vi.fn(),enrichContact:vi.fn(),listKeepInTouch:vi.fn(),setKeepInTouch:vi.fn(),snoozeKeepInTouch:vi.fn(),markContacted:vi.fn(),contactFiles:vi.fn(),fileStars:vi.fn().mockResolvedValue([]),setFileStar:vi.fn().mockResolvedValue(undefined),openAttachment:vi.fn(),resolveContactIds:vi.fn(),listContactGroups:vi.fn(),createContactGroup:vi.fn(),updateContactGroup:vi.fn(),addContactGroupMembers:vi.fn(),removeContactGroupMembers:vi.fn(),deleteContactGroup:vi.fn(),mergeContacts:vi.fn(),listContactTasks:vi.fn().mockResolvedValue([]),listOpenPromises:vi.fn().mockResolvedValue([]),noteBacklinks:vi.fn()}}));

describe("ContactsWorkspace",()=>{
  beforeEach(()=>{
    localStorage.clear();
    resetContactsMailClientMocks();
    vi.mocked(mailClient.listContactTasks).mockResolvedValue([]);
    vi.mocked(mailClient.listOpenPromises).mockResolvedValue([]);
  });
  // Enhance With AI needs a key as well as the switch; tests that turn the switch on get one.
  beforeEach(async()=>{await setAiApiKey("test-key");});
  afterEach(async()=>{cleanup();resetStashedEditForTests();vi.clearAllMocks();localStorage.clear();await clearAiApiKey();});

  it("shows Profile Suggestions only with a provider chosen, and explains a missing key instead of failing on click",async()=>{
    localStorage.setItem("threestrands.settings.ai.features",JSON.stringify({contactEnrichment:true}));
    const {unmount}=render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    // The switch alone is not enough: with no provider chosen, the card isn't offered.
    expect(screen.queryByRole("region",{name:"Profile Suggestions"})).not.toBeInTheDocument();
    unmount();

    localStorage.setItem("threestrands.settings.ai.provider","openai");
    await clearAiApiKey();
    const onOpenAiSettings=vi.fn();
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()} onOpenAiSettings={onOpenAiSettings}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    const card=screen.getByRole("region",{name:"Profile Suggestions"});
    expect(await within(card).findByText("Set up an AI provider and API key in AI settings to fill empty fields from your emails.")).toBeInTheDocument();
    expect(within(card).queryByRole("button",{name:/Enhance With AI/})).not.toBeInTheDocument();
    fireEvent.click(within(card).getByRole("button",{name:"AI Settings"}));
    expect(onOpenAiSettings).toHaveBeenCalledTimes(1);
    expect(mailClient.enrichContact).not.toHaveBeenCalled();
  });

  it("hides the context rail with Toggle Side Panel or its divider, for contacts and groups alike",async()=>{
    localStorage.setItem("threestrands.settings.ai.provider","openai");
    localStorage.setItem("threestrands.settings.ai.features",JSON.stringify({contactEnrichment:true}));
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    const rail=screen.getByRole("complementary",{name:"Contact context"});
    expect(screen.getByRole("separator",{name:"Resize Contact context"})).toHaveAttribute("aria-controls",rail.id);
    act(()=>runWorkspaceCommand("sidePanel.toggle"));
    expect(screen.queryByRole("complementary",{name:"Contact context"})).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button",{name:"Show Contact context"}));
    expect(screen.getByRole("complementary",{name:"Contact context"})).toBeInTheDocument();
    act(()=>runWorkspaceCommand("sidePanel.toggle"));
    cleanup();
    const board:ContactGroup={id:"group-hidden",name:"Hidden board",memberIds:[jane.id],createdAt:"2026-10-01T00:00:00Z",updatedAt:"2026-10-01T00:00:00Z"};
    vi.mocked(mailClient.listContactGroups).mockResolvedValue([board]);
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()} initialView="groups"/>);
    expect(await screen.findByRole("button",{name:"Show Group context"})).toBeInTheDocument();
    expect(screen.queryByRole("complementary",{name:"Group context"})).not.toBeInTheDocument();
  });

  it("puts profile suggestions and recent emails in the context rail",async()=>{
    localStorage.setItem("threestrands.settings.ai.provider","openai");
    localStorage.setItem("threestrands.settings.ai.features",JSON.stringify({contactEnrichment:true}));
    const page=(start:number,count:number)=>Array.from({length:count},(_,index)=>({threadId:`thread-${start+index}`,accountId:"me@example.com",contactEmail:"jane@example.com",subject:`Subject ${start+index}`,snippet:"",sentAt:"2026-09-20T00:00:00Z",labels:[]}));
    vi.mocked(mailClient.contactTimeline).mockImplementation(async(_id,offset)=>offset===0?page(0,20):page(20,2));
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    const rail=screen.getByRole("complementary",{name:"Contact context"});
    const suggestions=within(rail).getByRole("region",{name:"Profile Suggestions"});
    const profileHeading=within(suggestions).getByRole("heading",{name:"Profile Suggestions"});
    const profileGlyph=profileHeading.querySelector(".context-row-glyph");
    expect(profileGlyph).toHaveAttribute("aria-hidden","true");
    expect(profileGlyph?.querySelector("svg")).toBeInTheDocument();
    expect(within(suggestions).queryByRole("button",{name:"Profile Suggestions"})).not.toBeInTheDocument();
    expect(await within(rail).findByRole("button",{name:/Enhance With AI/})).toBeInTheDocument();
    const recent=await within(rail).findByRole("region",{name:"Recent emails"});
    const caret=within(recent).getByRole("button",{name:"Recent emails"}).querySelector(".context-row-glyph svg");
    expect(caret).not.toBeNull();
    expect(within(recent).getAllByRole("button",{name:/^Subject/})).toHaveLength(8);
    expect(within(recent).queryByRole("button",{name:"Load older emails"})).not.toBeInTheDocument();
    fireEvent.click(within(recent).getByRole("button",{name:"Show 12 more"}));
    fireEvent.click(within(recent).getByRole("button",{name:"Load older emails"}));
    await waitFor(()=>expect(within(recent).getAllByRole("button",{name:/^Subject/})).toHaveLength(22));
    expect(mailClient.contactTimeline).toHaveBeenLastCalledWith(jane.id,20,20,undefined);
    expect(within(recent).queryByRole("button",{name:"Load older emails"})).not.toBeInTheDocument();
  });

  it("shows only open commitments for the selected contact and opens their sources", async () => {
    const onOpenTask = vi.fn();
    const onOpenThread = vi.fn();
    vi.mocked(mailClient.listContactTasks).mockResolvedValue([
      threadTask({ id: "waiting", title: "Confirm delivery", kind: "waiting_for", sourceMessageId: "tracked" }),
      threadTask({ id: "completed", title: "File paperwork", status: "completed" }),
    ]);
    const promise = { thread: todayThread("promise-thread"), messageId: "promise", sentAt: "", recipients: ["Jane <jane@example.com>"], excerpt: "I will bring samples." };
    vi.mocked(mailClient.listOpenPromises).mockResolvedValue([
      promise,
      { ...promise, messageId: "tracked", excerpt: "Already tracked" },
      { ...promise, messageId: "unrelated", recipients: ["other@example.com"], excerpt: "Another person's promise" },
    ]);
    render(<ContactsWorkspace onOpenThread={onOpenThread} onOpenTask={onOpenTask} onSaved={vi.fn()}/>);
    const card = await screen.findByRole("region", { name: "Open Commitments" });
    const promiseRow = await within(card).findByRole("button", { name: /I will bring samples/ });
    expect(within(card).getByText("Waiting on them")).toBeInTheDocument();
    expect(within(card).queryByText(/File paperwork|Already tracked|Another person's promise/)).not.toBeInTheDocument();
    fireEvent.click(within(card).getByRole("button", { name: /Confirm delivery/ }));
    fireEvent.click(promiseRow);
    expect(onOpenTask).toHaveBeenCalledWith("waiting");
    expect(onOpenThread).toHaveBeenCalledWith("promise-thread");
  });

  it("omits Open Commitments when the selected contact has none", async () => {
    vi.mocked(mailClient.listContactTasks).mockResolvedValue([]);
    vi.mocked(mailClient.listOpenPromises).mockResolvedValue([]);
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await waitFor(() => expect(mailClient.listContactTasks).toHaveBeenCalledWith(jane.id));
    expect(screen.queryByRole("region", { name: "Open Commitments" })).not.toBeInTheDocument();
  });

  it("lists notes that mention any of the person's addresses and opens one at its mention",async()=>{
    const onOpenNote=vi.fn();
    vi.mocked(mailClient.getContactProfile).mockResolvedValue({...jane,addresses:["jane@example.com","Jane.Doe@Work.example"]});
    const mention={version:1 as const,kind:"contact" as const,id:"jane.doe@work.example",contact:jane.id};
    vi.mocked(mailClient.noteBacklinks).mockImplementation(async reference=>reference.id==="jane.doe@work.example"?[{noteId:"daily:2026-11-10",title:"2026-11-10",dailyDate:"2026-11-10",context:"9:30am met with Jane Doe for Planning",reference:mention}]:[]);
    render(<ContactsWorkspace onOpenThread={vi.fn()} onOpenNote={onOpenNote} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    const rail=await screen.findByRole("complementary",{name:"Contact context"});
    const notes=await within(rail).findByRole("region",{name:"Notes"});
    expect(mailClient.noteBacklinks).toHaveBeenCalledWith({version:1,kind:"contact",id:"jane@example.com"});
    expect(mailClient.noteBacklinks).toHaveBeenCalledWith({version:1,kind:"contact",id:"jane.doe@work.example"});
    fireEvent.click(within(notes).getByRole("button",{name:/2026-11-10/}));
    expect(onOpenNote).toHaveBeenCalledWith("daily:2026-11-10",undefined,expect.stringMatching(/^threestrands:contact\//));
  });

  it("lists the person's files in the rail and opens them or their email",async()=>{
    const onOpenThread=vi.fn();
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([{threadId:"report-thread",accountId:"me@example.com",contactEmail:"jane@example.com",subject:"Report",snippet:"",sentAt:"2026-09-20T00:00:00Z",labels:[]}]);
    vi.mocked(mailClient.contactFiles).mockResolvedValue({files:[{threadId:"report-thread",messageId:"report-message",subject:"Report",sentAt:"2026-09-20T00:00:00Z",attachment:{id:"report-pdf",filename:"September.pdf",mimeType:"application/pdf",size:1200,contentId:null,inline:false}}],total:1});
    vi.mocked(mailClient.openAttachment).mockResolvedValue(undefined);
    render(<ContactsWorkspace onOpenThread={onOpenThread} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    const rail=screen.getByRole("complementary",{name:"Contact context"});
    const files=await within(rail).findByRole("region",{name:"Files"});
    expect(mailClient.contactFiles).toHaveBeenCalledWith(jane.id,expect.any(Number));
    // Files sit above Recent emails, in the same order as the email sidebar.
    expect(files.compareDocumentPosition(within(rail).getByRole("region",{name:"Recent emails"}))&Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    fireEvent.click(within(files).getByRole("button",{name:/^September\.pdf/}));
    expect(mailClient.openAttachment).toHaveBeenCalledWith("report-message","report-pdf");
    fireEvent.click(within(files).getByRole("button",{name:"Show the email with September.pdf"}));
    expect(onOpenThread).toHaveBeenCalledWith("report-thread");
  });

  it("leaves out the rail when there is no history and AI is off",async()=>{
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    expect(screen.queryByRole("complementary",{name:"Contact context"})).not.toBeInTheDocument();
  });

  it("shows email volume and the last contact date in the header",async()=>{
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    const meta=document.querySelector(".contact-identity-meta");
    expect(meta).toHaveTextContent("3 sent · 2 received");
    expect(meta).toHaveTextContent(/Last contact/);
  });

  it("groups favorites first and sorts each group by recent activity",async()=>{
    vi.mocked(mailClient.listContactProfiles).mockResolvedValue([jane,favoriteContact,newerContact]);
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    const favorites=screen.getByRole("region",{name:"Favorites"});
    const recent=screen.getByRole("region",{name:"Recent contacts"});
    expect(within(favorites).getAllByRole("button").map(button=>button.querySelector(".contact-list-copy strong")?.textContent)).toEqual(["Favorite Person"]);
    expect(within(recent).getAllByRole("button").map(button=>button.querySelector(".contact-list-copy strong")?.textContent)).toEqual(["Newer Person","Jane Doe"]);
    expect(screen.getByText("Favorites first · then recent activity")).toBeInTheDocument();
  });

  it("saves favorite changes immediately without saving other edits",async()=>{
    const onSaved=vi.fn();
    vi.mocked(mailClient.saveContactProfile).mockImplementation(async request=>({...jane,favorite:request.favorite}));
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={onSaved}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.change(field("Company"),{target:{value:"Unsaved Company"}});

    fireEvent.click(screen.getByRole("button",{name:"Favorite Contact"}));
    await waitFor(()=>expect(mailClient.saveContactProfile).toHaveBeenCalledWith(expect.objectContaining({id:jane.id,favorite:true,company:null})));
    await waitFor(()=>expect(screen.getByRole("button",{name:"Favorite Contact"})).toHaveAttribute("aria-pressed","true"));
    expect(field("Company")).toHaveValue("Unsaved Company");
    expect(within(screen.getByRole("region",{name:"Favorites"})).getByRole("button",{name:/Jane Doe/})).toBeInTheDocument();
    expect(onSaved).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button",{name:"Favorite Contact"}));
    await waitFor(()=>expect(mailClient.saveContactProfile).toHaveBeenLastCalledWith(expect.objectContaining({id:jane.id,favorite:false,company:null})));
    await waitFor(()=>expect(screen.getByRole("button",{name:"Favorite Contact"})).toHaveAttribute("aria-pressed","false"));
    expect(field("Company")).toHaveValue("Unsaved Company");
  });

  it("keeps an unsaved edit when favoriting a mail-derived person creates their profile",async()=>{
    const derived={...jane,id:"derived:jane@example.com"};
    let saved:ContactProfile|null=null;
    vi.mocked(mailClient.listContactProfiles).mockResolvedValue([derived]);
    vi.mocked(mailClient.getContactProfile).mockImplementation(async()=>saved??derived);
    vi.mocked(mailClient.saveContactProfile).mockImplementation(async request=>{
      saved={...derived,id:"contact:saved-jane",favorite:request.favorite};
      return saved;
    });
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.change(field("Company"),{target:{value:"Unsaved Company"}});

    fireEvent.click(screen.getByRole("button",{name:"Favorite Contact"}));

    await waitFor(()=>expect(mailClient.getContactProfile).toHaveBeenCalledWith("contact:saved-jane"));
    expect(mailClient.saveContactProfile).toHaveBeenCalledWith(expect.objectContaining({id:derived.id,favorite:true,company:null}));
    expect(field("Company")).toHaveValue("Unsaved Company");
    expect(screen.getByRole("button",{name:"Favorite Contact"})).toHaveAttribute("aria-pressed","true");
  });

  it("leaves the favorite unchanged when its immediate save fails",async()=>{
    vi.mocked(mailClient.saveContactProfile).mockRejectedValueOnce(new Error("Could not save favorite"));
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(screen.getByRole("button",{name:"Favorite Contact"}));
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not save favorite");
    expect(screen.getByRole("button",{name:"Favorite Contact"})).toHaveAttribute("aria-pressed","false");
  });

  it("restores independent tab selections after leaving Contacts",async()=>{
    const board:ContactGroup={id:"board",name:"Board",memberIds:[],createdAt:"2026-10-01T00:00:00Z",updatedAt:"2026-10-01T00:00:00Z"};
    const family={...board,id:"family",name:"Family"};
    vi.mocked(mailClient.listContactProfiles).mockResolvedValue([jane,favoriteContact,newerContact]);
    vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>[jane,favoriteContact,newerContact].find(item=>item.id===id)??null);
    vi.mocked(mailClient.listKeepInTouch).mockResolvedValue([jane,newerContact].map(item=>({...item,keepInTouch:{...item.keepInTouch,intervalDays:30},keepInTouchDueAt:"2026-01-01T00:00:00Z"})));
    vi.mocked(mailClient.listContactGroups).mockResolvedValue([board,family]);
    const props={onOpenThread:vi.fn(),onSaved:vi.fn(),accountId:"work"};
    const first=render(<ContactsWorkspace {...props}/>);
    fireEvent.click(await screen.findByRole("button",{name:/Favorite Person/}));
    await screen.findByRole("heading",{name:"Favorite Person"});
    fireEvent.click(screen.getByRole("tab",{name:/Keep in Touch/}));
    fireEvent.click(await screen.findByRole("button",{name:/Newer Person/}));
    await screen.findByRole("heading",{name:"Newer Person"});
    fireEvent.click(screen.getByRole("button",{name:"Edit Contact"}));
    fireEvent.change(screen.getByRole("textbox",{name:"Role"}),{target:{value:"Updated role"}});
    fireEvent.click(screen.getByRole("button",{name:/Save Contact/}));
    await waitFor(()=>expect(mailClient.saveContactProfile).toHaveBeenCalledWith(expect.objectContaining({id:newerContact.id,role:"Updated role"})));
    await waitFor(()=>expect(screen.queryByRole("region",{name:"Save changes"})).not.toBeInTheDocument());
    fireEvent.click(screen.getByRole("tab",{name:"All Contacts"}));
    expect(await screen.findByRole("heading",{name:"Favorite Person"})).toBeVisible();
    fireEvent.click(screen.getByRole("tab",{name:"Groups"}));
    fireEvent.click(await screen.findByRole("button",{name:/Family.*0 members/}));
    first.unmount();
    const second=render(<ContactsWorkspace {...props} initialView="groups"/>);
    expect(await screen.findByRole("button",{name:/Family.*0 members/})).toHaveAttribute("aria-pressed","true");
    fireEvent.click(screen.getByRole("tab",{name:/Keep in Touch/}));
    expect(await screen.findByRole("heading",{name:"Newer Person"})).toBeVisible();
    expect(screen.getByRole("button",{name:/Newer Person/})).toHaveAttribute("aria-pressed","true");
    fireEvent.click(screen.getByRole("tab",{name:"All Contacts"}));
    expect(await screen.findByRole("heading",{name:"Favorite Person"})).toBeVisible();
    second.unmount();
    render(<ContactsWorkspace {...props} accountId="personal"/>);
    await screen.findByRole("button",{name:/Jane Doe/});
    expect(screen.getByRole("button",{name:/Jane Doe/})).toHaveAttribute("aria-pressed","true");
  });

  it("falls back when a remembered contact or group was deleted",async()=>{
    const key=(view:string)=>`threestrands.contacts.selection.${JSON.stringify([null,view])}`;
    for(const view of ["all","keepInTouch","groups"])localStorage.setItem(key(view),"deleted");
    const group:ContactGroup={id:"remaining",name:"Remaining",memberIds:[],createdAt:"2026-10-01T00:00:00Z",updatedAt:"2026-10-01T00:00:00Z"};
    vi.mocked(mailClient.listContactGroups).mockResolvedValue([group]);
    vi.mocked(mailClient.listKeepInTouch).mockResolvedValue([{...jane,keepInTouchDueAt:"2026-01-01T00:00:00Z"}]);
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await waitFor(()=>expect(localStorage.getItem(key("all"))).toBe(jane.id));
    fireEvent.click(screen.getByRole("tab",{name:/Keep in Touch/}));
    await waitFor(()=>expect(localStorage.getItem(key("keepInTouch"))).toBe(jane.id));
    fireEvent.click(screen.getByRole("tab",{name:"Groups"}));
    expect(screen.getByRole("button",{name:/Remaining.*0 members/})).toHaveAttribute("aria-pressed","true");
  });

  it("selects the contact opened from the conversation pane",async()=>{
    localStorage.setItem(`threestrands.contacts.selection.${JSON.stringify([null,"all"])}`,jane.id);
    vi.mocked(mailClient.listContactProfiles).mockResolvedValue([jane,favoriteContact]);
    vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>id===favoriteContact.id?favoriteContact:jane);
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()} initialContactId={favoriteContact.id}/>);
    await screen.findByRole("heading",{name:"Favorite Person"});
    const target=screen.getByRole("button",{name:/Favorite Person/});
    expect(target).toHaveAttribute("aria-pressed","true");
  });

  it("requires explicit use of each AI suggestion before saving it",async()=>{
    localStorage.setItem("threestrands.settings.ai.provider","openai");
    localStorage.setItem("threestrands.settings.ai.features",JSON.stringify({contactEnrichment:true}));
    vi.mocked(mailClient.enrichContact).mockResolvedValue({suggestions:[{field:"company",value:"Acme",sourceMessageId:"m1",sourceThreadId:"thread-1",excerpt:"I work at Acme."}],messagesReviewed:3,hasMore:false});
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(await screen.findByRole("button",{name:/Enhance With AI/}));
    const evidence=(await screen.findByText("I work at Acme.")).closest("article") as HTMLElement;
    expect(within(evidence).getByText("Company")).toBeInTheDocument();
    expect(within(evidence).getByText("From the email")).toBeInTheDocument();
    expect(mailClient.saveContactProfile).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button",{name:"Use suggestion"}));
    expect(mailClient.saveContactProfile).not.toHaveBeenCalled();
    expect(field("Company")).toHaveValue("Acme");
    expect(screen.getByRole("region",{name:"Save changes"})).toHaveTextContent("Unsaved changes");
    await waitFor(()=>expect(document.activeElement).toBe(screen.getByLabelText("Company")));
    expect(screen.getByRole("button",{name:/Jane Doe/})).toHaveAttribute("aria-pressed","true");
  });

  it("omits the quoted evidence line when it just repeats the suggested value",async()=>{
    localStorage.setItem("threestrands.settings.ai.provider","openai");
    localStorage.setItem("threestrands.settings.ai.features",JSON.stringify({contactEnrichment:true}));
    vi.mocked(mailClient.enrichContact).mockResolvedValue({suggestions:[{field:"link",value:"https://www.linkedin.com/in/janedoe",sourceMessageId:"m1",sourceThreadId:"thread-1",excerpt:"https://www.linkedin.com/in/janedoe"}],messagesReviewed:3,hasMore:false});
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(await screen.findByRole("button",{name:/Enhance With AI/}));
    await screen.findByText("Link");
    expect(screen.getByText("https://www.linkedin.com/in/janedoe")).toBeInTheDocument();
    expect(screen.queryByText("From the email")).not.toBeInTheDocument();
  });

  it("saves a phone number with the profile form and clears it to null",async()=>{
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.change(field("Phone"),{target:{value:"  +1 (555) 234-5678  "}});
    fireEvent.click(screen.getByRole("button",{name:/Save Contact/}));
    await waitFor(()=>expect(mailClient.saveContactProfile).toHaveBeenCalledWith(expect.objectContaining({phone:"+1 (555) 234-5678"})));
    fireEvent.change(field("Phone"),{target:{value:""}});
    fireEvent.click(screen.getByRole("button",{name:/Save Contact/}));
    await waitFor(()=>expect(mailClient.saveContactProfile).toHaveBeenLastCalledWith(expect.objectContaining({phone:null})));
  });

  it("suggests and applies a phone number from Enhance With AI when Phone is empty",async()=>{
    localStorage.setItem("threestrands.settings.ai.provider","openai");
    localStorage.setItem("threestrands.settings.ai.features",JSON.stringify({contactEnrichment:true}));
    vi.mocked(mailClient.enrichContact).mockResolvedValue({suggestions:[{field:"phone",value:"+1 (555) 234-5678",sourceMessageId:"m1",sourceThreadId:"thread-1",excerpt:"You can reach me at +1 (555) 234-5678."}],messagesReviewed:1,hasMore:false});
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(await screen.findByRole("button",{name:/Enhance With AI/}));
    const card=(await screen.findByText("You can reach me at +1 (555) 234-5678.")).closest("article") as HTMLElement;
    expect(within(card).getByText("Phone")).toBeInTheDocument();
    expect(within(card).getByText("+1 (555) 234-5678")).toBeInTheDocument();
    fireEvent.click(within(card).getByRole("button",{name:"Use suggestion"}));
    expect(mailClient.saveContactProfile).not.toHaveBeenCalled();
    expect(screen.getByLabelText("Phone")).toHaveValue("+1 (555) 234-5678");
    expect(screen.queryByRole("button",{name:"Use suggestion"})).not.toBeInTheDocument();
  });

  it("enhances with the fast model, reasoning off, when one is set",async()=>{
    localStorage.setItem("threestrands.settings.ai.provider","openai");
    localStorage.setItem("threestrands.settings.ai.model","gpt-4o");
    localStorage.setItem("threestrands.settings.ai.fastModel","gpt-4o-mini");
    localStorage.setItem("threestrands.settings.ai.features",JSON.stringify({contactEnrichment:true}));
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(await screen.findByRole("button",{name:/Enhance With AI/}));
    await waitFor(()=>expect(mailClient.enrichContact).toHaveBeenCalledWith(jane.id,"openai","gpt-4o-mini",null,["company","phone","location","bio","link"],false,undefined,"off"));
  });

  it("offers more emails only after the first three produced suggestions",async()=>{
    localStorage.setItem("threestrands.settings.ai.provider","openai");
    localStorage.setItem("threestrands.settings.ai.features",JSON.stringify({contactEnrichment:true}));
    vi.mocked(mailClient.enrichContact)
      .mockResolvedValueOnce({suggestions:[{field:"company",value:"Acme",sourceMessageId:"m1",sourceThreadId:"thread-1",excerpt:"I work at Acme."}],messagesReviewed:3,hasMore:true})
      .mockResolvedValueOnce({suggestions:[{field:"location",value:"Boston",sourceMessageId:"m2",sourceThreadId:"thread-2",excerpt:"I live in Boston."}],messagesReviewed:9,hasMore:false});
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});

    fireEvent.click(await screen.findByRole("button",{name:/Enhance With AI/}));
    await screen.findByText("I work at Acme.");
    expect(screen.getByText("3 emails reviewed")).toBeInTheDocument();
    expect(mailClient.enrichContact).toHaveBeenCalledWith(jane.id,"openai","gpt-4o",null,["company","phone","location","bio","link"],false,undefined,"default");

    fireEvent.click(screen.getByRole("button",{name:"Search more emails"}));
    await screen.findByText("I live in Boston.");
    expect(screen.getByText("12 emails reviewed")).toBeInTheDocument();
    expect(screen.getByText("I work at Acme.")).toBeInTheDocument();
    expect(mailClient.enrichContact).toHaveBeenLastCalledWith(jane.id,"openai","gpt-4o",null,["company","phone","location","bio","link"],true,undefined,"default");
    expect(screen.queryByRole("button",{name:"Search more emails"})).not.toBeInTheDocument();
    expect(mailClient.saveContactProfile).not.toHaveBeenCalled();
  });

  it("only asks the AI to enhance the fields that are empty",async()=>{
    localStorage.setItem("threestrands.settings.ai.provider","openai");
    localStorage.setItem("threestrands.settings.ai.features",JSON.stringify({contactEnrichment:true}));
    vi.mocked(mailClient.enrichContact).mockResolvedValue({suggestions:[
      {field:"role",value:"CEO",sourceMessageId:"m1",sourceThreadId:"thread-1",excerpt:"I am the CEO."},
      {field:"company",value:"Acme",sourceMessageId:"m2",sourceThreadId:"thread-2",excerpt:"I work at Acme."},
    ],messagesReviewed:3,hasMore:false});
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(await screen.findByRole("button",{name:/Enhance With AI/}));
    const evidence=(await screen.findByText("I work at Acme.")).closest("article") as HTMLElement;
    // Name and Role already hold values, so they are never asked about, and
    // even a stray answer for them never surfaces.
    expect(mailClient.enrichContact).toHaveBeenCalledWith(jane.id,"openai","gpt-4o",null,["company","phone","location","bio","link"],false,undefined,"default");
    expect(within(evidence).getByText("Company")).toBeInTheDocument();
    expect(screen.queryByText("I am the CEO.")).not.toBeInTheDocument();
    expect(screen.queryByText("CEO")).not.toBeInTheDocument();
  });

  it("does not try to enhance a field filled in but not saved",async()=>{
    localStorage.setItem("threestrands.settings.ai.provider","openai");
    localStorage.setItem("threestrands.settings.ai.features",JSON.stringify({contactEnrichment:true}));
    vi.mocked(mailClient.enrichContact).mockResolvedValue({suggestions:[{field:"company",value:"Acme",sourceMessageId:"m1",sourceThreadId:"thread-1",excerpt:"I work at Acme."}],messagesReviewed:3,hasMore:false});
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.change(field("Company"),{target:{value:"Typed Co"}});
    fireEvent.click(await screen.findByRole("button",{name:/Enhance With AI/}));
    await screen.findByText("3 emails reviewed");
    expect(mailClient.enrichContact).toHaveBeenCalledWith(jane.id,"openai","gpt-4o",null,["phone","location","bio","link"],false,undefined,"default");
    // Even a stray suggestion for the typed field never surfaces.
    expect(screen.queryByText("I work at Acme.")).not.toBeInTheDocument();
    expect(field("Company")).toHaveValue("Typed Co");
    expect(mailClient.saveContactProfile).not.toHaveBeenCalled();
  });

  it("withdraws a suggestion when the user types into its field while enhancing",async()=>{
    localStorage.setItem("threestrands.settings.ai.provider","openai");
    localStorage.setItem("threestrands.settings.ai.features",JSON.stringify({contactEnrichment:true}));
    vi.mocked(mailClient.enrichContact).mockResolvedValue({suggestions:[{field:"company",value:"Acme",sourceMessageId:"m1",sourceThreadId:"thread-1",excerpt:"I work at Acme."}],messagesReviewed:3,hasMore:false});
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(await screen.findByRole("button",{name:/Enhance With AI/}));
    await screen.findByText("I work at Acme.");

    fireEvent.change(field("Company"),{target:{value:"Typed Co"}});
    expect(screen.queryByText("I work at Acme.")).not.toBeInTheDocument();
    expect(screen.queryByRole("button",{name:"Use suggestion"})).not.toBeInTheDocument();
    expect(mailClient.saveContactProfile).not.toHaveBeenCalled();

    // Clearing the field again makes the suggestion relevant once more.
    fireEvent.change(field("Company"),{target:{value:""}});
    await screen.findByText("I work at Acme.");
    fireEvent.click(screen.getByRole("button",{name:"Use suggestion"}));
    expect(mailClient.saveContactProfile).not.toHaveBeenCalled();
    expect(field("Company")).toHaveValue("Acme");
  });

  it("says so instead of asking the AI when every field already has a value",async()=>{
    localStorage.setItem("threestrands.settings.ai.provider","openai");
    localStorage.setItem("threestrands.settings.ai.features",JSON.stringify({contactEnrichment:true}));
    const filled:ContactProfile={...jane,role:"CEO",company:"Acme",phone:"+1 555-0100",location:"Boston",bio:"Builds things",links:["https://example.com"]};
    vi.mocked(mailClient.listContactProfiles).mockResolvedValue([filled]);
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(filled);
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    const enhance=await screen.findByRole("button",{name:/Enhance With AI/});
    fireEvent.click(enhance);
    expect(await within(enhance.closest("section")!).findByRole("alert")).toHaveTextContent("Every contact field already has a value.");
    expect(mailClient.enrichContact).not.toHaveBeenCalled();
  });

  it("reports enhancement failures and empty results beside the Enhance button",async()=>{
    localStorage.setItem("threestrands.settings.ai.provider","openai");
    localStorage.setItem("threestrands.settings.ai.features",JSON.stringify({contactEnrichment:true}));
    vi.mocked(mailClient.enrichContact).mockRejectedValueOnce("The AI provider returned invalid contact suggestions");
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    const enhance=await screen.findByRole("button",{name:/Enhance With AI/});
    const section=within(enhance.closest("section")!);
    fireEvent.click(enhance);
    expect(await section.findByRole("alert")).toHaveTextContent("The AI provider returned invalid contact suggestions");
    expect(screen.getAllByRole("alert")).toHaveLength(1);

    fireEvent.click(enhance);
    expect(await section.findByRole("status")).toHaveTextContent("No supported profile details were found in the available emails.");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("stays on a mail-derived person when accepting suggestions, and saving creates their profile",async()=>{
    localStorage.setItem("threestrands.settings.ai.provider","openai");
    localStorage.setItem("threestrands.settings.ai.features",JSON.stringify({contactEnrichment:true}));
    const derived={...jane,id:"derived:jane@example.com"};
    const saved={...jane,id:"contact:saved-jane",company:"Acme"};
    let didSave=false;
    vi.mocked(mailClient.listContactProfiles).mockImplementation(async()=>didSave?[favoriteContact,saved]:[favoriteContact,derived]);
    vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>id===saved.id?saved:derived);
    vi.mocked(mailClient.saveContactProfile).mockImplementation(async request=>{didSave=true;return {...saved,...request,id:saved.id};});
    vi.mocked(mailClient.enrichContact).mockResolvedValue({suggestions:[
      {field:"company",value:"Acme",sourceMessageId:"m1",sourceThreadId:"thread-1",excerpt:"I work at Acme."},
      {field:"location",value:"Boston",sourceMessageId:"m2",sourceThreadId:"thread-2",excerpt:"I live in Boston."},
    ],messagesReviewed:3,hasMore:false});
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()} initialContactId={derived.id}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(await screen.findByRole("button",{name:/Enhance With AI/}));
    await screen.findByText("I live in Boston.");

    const firstSuggestion = screen.getAllByRole("button",{name:"Use suggestion"})[0];
    if (!firstSuggestion) throw new Error("expected suggestion button");
    fireEvent.click(firstSuggestion);

    // Applying fills the draft in edit mode and saves nothing, so the
    // mail-derived person stays open under their derived id.
    expect(mailClient.saveContactProfile).not.toHaveBeenCalled();
    expect(screen.getByRole("button",{name:/Jane Doe/})).toHaveAttribute("aria-pressed","true");
    expect(screen.getByRole("textbox",{name:"Name"})).toHaveValue("Jane Doe");
    expect(field("Company")).toHaveValue("Acme");
    expect(screen.getByText("I live in Boston.")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button",{name:"Use suggestion"}));
    expect(field("Location")).toHaveValue("Boston");

    // Saving the edit creates the saved profile and moves to it.
    fireEvent.click(screen.getByRole("button",{name:/Save Contact/}));
    await waitFor(()=>expect(mailClient.saveContactProfile).toHaveBeenCalledWith(expect.objectContaining({id:derived.id,company:"Acme",location:"Boston"})));
    await waitFor(()=>expect(screen.getByRole("heading",{name:"Jane Doe"})).toBeInTheDocument());
    await waitFor(()=>expect(screen.getByRole("button",{name:/Jane Doe/})).toHaveAttribute("aria-pressed","true"));
  });

  it("offers places from the calendar in Location, choosing one with Enter and closing the list on Escape without leaving the editor",async()=>{
    vi.mocked(mailClient.listContactProfiles).mockResolvedValue([jane]);
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(jane);
    vi.mocked(mailClient.searchEventLocations).mockResolvedValue(["6480 Hamilton Ave, Pittsburgh, PA","6480 Steubenville Pike, Pittsburgh, PA"]);
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    const location=field("Location");
    expect(location).toHaveRole("combobox");
    fireEvent.change(location,{target:{value:"6480"}});
    const places=await screen.findByRole("listbox",{name:"Suggested places"});
    expect(mailClient.searchEventLocations).toHaveBeenCalledWith("6480");
    fireEvent.keyDown(location,{key:"Escape"});
    expect(places).not.toBeInTheDocument();
    expect(screen.getByRole("textbox",{name:"Name"})).toBeInTheDocument();
    fireEvent.change(location,{target:{value:"6480 "}});
    await screen.findByRole("listbox",{name:"Suggested places"});
    fireEvent.keyDown(location,{key:"ArrowDown"});
    fireEvent.keyDown(location,{key:"Enter"});
    expect(location).toHaveValue("6480 Steubenville Pike, Pittsburgh, PA");
    expect(mailClient.saveContactProfile).not.toHaveBeenCalled();
  });

  it("keeps an edited contact open when a suggestion removes them from the search results",async()=>{
    localStorage.setItem("threestrands.settings.ai.provider","openai");
    localStorage.setItem("threestrands.settings.ai.features",JSON.stringify({contactEnrichment:true}));
    let applied=false;
    vi.mocked(mailClient.listContactProfiles).mockImplementation(async()=>applied?[favoriteContact]:[jane,favoriteContact]);
    vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>id===favoriteContact.id?favoriteContact:jane);
    vi.mocked(mailClient.saveContactProfile).mockImplementation(async request=>{applied=true;return {...jane,...request,id:jane.id};});
    vi.mocked(mailClient.enrichContact).mockResolvedValue({suggestions:[{field:"role",value:"CEO",sourceMessageId:"m1",sourceThreadId:"thread-1",excerpt:"I am the CEO."}],messagesReviewed:3,hasMore:false});
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.change(screen.getByRole("textbox",{name:"Search Contacts"}),{target:{value:"Founder"}});
    await waitFor(()=>expect(mailClient.listContactProfiles).toHaveBeenLastCalledWith("Founder",500,undefined));
    // Only a cleared field can be enhanced; accepting the suggestion then
    // changes the term they were searched by.
    fireEvent.click(screen.getByRole("button",{name:"Edit Contact"}));
    fireEvent.change(screen.getByLabelText("Role"),{target:{value:""}});
    fireEvent.click(await screen.findByRole("button",{name:/Enhance With AI/}));
    await screen.findByText("I am the CEO.");

    fireEvent.click(screen.getByRole("button",{name:"Use suggestion"}));

    await waitFor(()=>expect(screen.getByDisplayValue("CEO")).toBeInTheDocument());
    expect(screen.getByDisplayValue("Jane Doe")).toBeInTheDocument();
    expect(screen.getByRole("textbox",{name:"Search Contacts"})).toHaveValue("Founder");
  });

  it("confirms deletion of a saved profile",async()=>{
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(screen.getByRole("button",{name:"Delete Contact"}));
    fireEvent.click(screen.getByRole("button",{name:"Confirm"}));
    await waitFor(()=>expect(mailClient.deleteContactProfile).toHaveBeenCalledWith(jane.id));
  });

  it("moves the selection through the ordered contact list with arrow keys",async()=>{
    vi.mocked(mailClient.listContactProfiles).mockResolvedValue([jane,favoriteContact,newerContact]);
    vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>id===favoriteContact.id?favoriteContact:id===newerContact.id?newerContact:jane);
    installTestShortcuts({focusedPane:"contacts"});
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});

    const pressed=(name:RegExp)=>expect(screen.getByRole("button",{name})).toHaveAttribute("aria-pressed","true");
    const notPressed=(name:RegExp)=>expect(screen.getByRole("button",{name})).toHaveAttribute("aria-pressed","false");
    pressed(/Jane Doe/);

    // The list selection must move synchronously with each keypress, before
    // the selected profile finishes loading into the editor.
    fireEvent.keyDown(window,{key:"ArrowUp"});
    pressed(/Newer Person/);notPressed(/Jane Doe/);
    await screen.findByRole("heading",{name:"Newer Person"});

    fireEvent.keyDown(window,{key:"ArrowUp"});
    pressed(/Favorite Person/);notPressed(/Newer Person/);
    await screen.findByRole("heading",{name:"Favorite Person"});

    fireEvent.keyDown(window,{key:"ArrowUp"});
    pressed(/Favorite Person/);
    expect(screen.getByRole("heading",{name:"Favorite Person"})).toBeInTheDocument();

    fireEvent.keyDown(window,{key:"ArrowDown"});
    pressed(/Newer Person/);notPressed(/Favorite Person/);
    await screen.findByRole("heading",{name:"Newer Person"});

    const search=screen.getByRole("textbox",{name:"Search Contacts"});
    search.focus();
    fireEvent.keyDown(search,{key:"ArrowDown"});
    pressed(/Newer Person/);notPressed(/Jane Doe/);
    expect(screen.getByRole("heading",{name:"Newer Person"})).toBeInTheDocument();
  });
});
