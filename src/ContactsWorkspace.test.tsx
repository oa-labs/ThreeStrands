import { installTestShortcuts } from "./test/commandContext";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ContactGroup, ContactProfile } from "./domain";
import { ContactsWorkspace, resetStashedEditForTests } from "./ContactsWorkspace";
import { runWorkspaceCommand, workspaceCommandAvailable } from "./workspaceCommands";
import { mailClient } from "./data/client";
import { clearAiApiKey, setAiApiKey } from "./aiSettings";
import { expectPrimaryActionLast, expectSharedButtons } from "./test/sharedButtons";
import { contactProfile } from "./test/contactProfile";

vi.mock("./data/client",()=>({mailClient:{rankContactGroupCandidates:vi.fn().mockResolvedValue([]),searchEventLocations:vi.fn().mockResolvedValue([]),listContactProfiles:vi.fn(),getContactProfile:vi.fn(),saveContactProfile:vi.fn(),deleteContactProfile:vi.fn(),contactTimeline:vi.fn(),contactGroupTimeline:vi.fn(),enrichContact:vi.fn(),listKeepInTouch:vi.fn(),setKeepInTouch:vi.fn(),snoozeKeepInTouch:vi.fn(),markContacted:vi.fn(),contactFiles:vi.fn(),fileStars:vi.fn().mockResolvedValue([]),setFileStar:vi.fn().mockResolvedValue(undefined),openAttachment:vi.fn(),resolveContactIds:vi.fn(),listContactGroups:vi.fn(),createContactGroup:vi.fn(),updateContactGroup:vi.fn(),addContactGroupMembers:vi.fn(),removeContactGroupMembers:vi.fn(),deleteContactGroup:vi.fn(),mergeContacts:vi.fn(),noteBacklinks:vi.fn()}}));

const jane:ContactProfile=contactProfile({id:"contact:jane@example.com",displayName:"Jane Doe",role:"Founder",addresses:["jane@example.com"],sentCount:3,receivedCount:2,lastInteractedAt:"2026-09-20T00:00:00Z"});
const favoriteContact:ContactProfile={...jane,id:"contact:favorite@example.com",displayName:"Favorite Person",favorite:true,addresses:["favorite@example.com"],lastInteractedAt:"2026-09-10T00:00:00Z"};
// Empty optional fields start collapsed behind an "Add" button.
const field=(label:string)=>{const add=screen.queryByRole("button",{name:`Add ${label.toLowerCase()}`});if(add){fireEvent.click(add);return screen.getByLabelText(label);}if(!screen.queryByLabelText(label))fireEvent.click(screen.getByRole("button",{name:"Edit Contact"}));return screen.getByLabelText(label);};
const newerContact:ContactProfile={...jane,id:"contact:newer@example.com",displayName:"Newer Person",addresses:["newer@example.com"],lastInteractedAt:"2026-09-24T00:00:00Z"};

describe("ContactsWorkspace",()=>{
  beforeEach(()=>{
    localStorage.clear();
    vi.mocked(mailClient.rankContactGroupCandidates).mockResolvedValue([]);
    vi.mocked(mailClient.listContactProfiles).mockResolvedValue([jane]);
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(jane);
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([]);
    vi.mocked(mailClient.contactGroupTimeline).mockResolvedValue([]);
    vi.mocked(mailClient.saveContactProfile).mockImplementation(async request=>({...jane,...request,id:request.id??jane.id,sentCount:3,receivedCount:2,lastInteractedAt:jane.lastInteractedAt}));
    vi.mocked(mailClient.deleteContactProfile).mockResolvedValue(undefined);
    vi.mocked(mailClient.enrichContact).mockResolvedValue({suggestions:[],messagesReviewed:0,hasMore:false});
    vi.mocked(mailClient.listKeepInTouch).mockResolvedValue([]);
    vi.mocked(mailClient.contactFiles).mockResolvedValue({files:[],total:0});
    vi.mocked(mailClient.listContactGroups).mockResolvedValue([]);
  });
  // Enhance With AI needs a key as well as the switch; tests that turn the switch on get one.
  beforeEach(async()=>{await setAiApiKey("test-key");});
  afterEach(async()=>{cleanup();resetStashedEditForTests();vi.clearAllMocks();localStorage.clear();await clearAiApiKey();});

  it("refreshes a connected Mac profile when its source changes", async () => {
    const source = { ...jane, id: "derived:mac:jane" };
    vi.mocked(mailClient.listContactProfiles).mockResolvedValue([source]);
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(source);
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    const updated = { ...source, displayName: "Updated on Mac" };
    vi.mocked(mailClient.listContactProfiles).mockResolvedValue([updated]);
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(updated);
    fireEvent(window, new Event("threestrands:system-contacts-changed"));
    expect(await screen.findByRole("heading",{name:"Updated on Mac"})).toBeVisible();
    expect(screen.queryByRole("button", { name: "Delete Contact" })).not.toBeInTheDocument();
  });

  it("preserves unsaved contact edits during a background Mac refresh", async () => {
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(screen.getByRole("button",{name:"Edit Contact"}));
    const name = screen.getByRole("textbox",{name:"Name"});
    fireEvent.change(name, { target: { value: "My unsaved name" } });
    const calls = vi.mocked(mailClient.getContactProfile).mock.calls.length;
    fireEvent(window, new Event("threestrands:system-contacts-changed"));
    expect(mailClient.getContactProfile).toHaveBeenCalledTimes(calls);
    expect(name).toHaveValue("My unsaved name");
    expect(screen.getByRole("region", { name: "Save changes" })).toBeVisible();
  });

  it("saves from editing fields with Mod+Enter and creates contacts and groups with scoped shortcuts", async () => {
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()} />);
    installTestShortcuts({ focusedPane: "contacts" });
    await screen.findByRole("heading",{name:"Jane Doe"});
    // Read mode holds no name field. The Edit button enters edit mode, where
    // the compose scope makes Shift+N typing instead of New Contact.
    fireEvent.click(screen.getByRole("button",{name:"Edit Contact"}));
    const name = screen.getByRole("textbox",{name:"Name"});
    fireEvent.change(name, { target: { value: "Edited Jane" } });
    fireEvent.keyDown(name, { key: "N", shiftKey: true });
    expect(name).toHaveValue("Edited Jane");
    expect(screen.queryByRole("dialog",{name:"New Contact"})).not.toBeInTheDocument();
    fireEvent.keyDown(name, { key: "Enter", ctrlKey: true });
    await waitFor(() => expect(mailClient.saveContactProfile).toHaveBeenCalledWith(expect.objectContaining({ displayName: "Edited Jane" })));
    await waitFor(() => expect(screen.queryByRole("region", { name: "Save changes" })).not.toBeInTheDocument());
    await waitFor(() => expect(screen.getByRole("heading",{name:"Edited Jane"})).toBeInTheDocument());
    fireEvent.keyDown(document.body, { key: "N", shiftKey: true });
    const dialog = await screen.findByRole("dialog",{name:"New Contact"});
    expect(within(dialog).getByLabelText("Name")).toHaveValue("");
    fireEvent.click(within(dialog).getByRole("button",{name:"Cancel"}));
    expect(screen.queryByRole("dialog",{name:"New Contact"})).not.toBeInTheDocument();
    fireEvent.keyDown(document.body, { key: "G", shiftKey: true });
    expect(await screen.findByRole("textbox", { name: "Group Name" })).toBeInTheDocument();
  });
  it("merges selected saved contacts and refreshes groups, reminders, and the surviving profile",async()=>{
    vi.mocked(mailClient.listContactProfiles).mockResolvedValue([jane,newerContact]);
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([{threadId:"history",accountId:"me@example.com",contactEmail:"jane@example.com",subject:"History",snippet:"",sentAt:"2026-09-20T00:00:00Z",labels:[]}]);
    const merged={...jane,addresses:[...jane.addresses,...newerContact.addresses]};
    vi.mocked(mailClient.mergeContacts).mockImplementation(async()=>{
      vi.mocked(mailClient.listContactProfiles).mockResolvedValue([merged]);
      vi.mocked(mailClient.getContactProfile).mockResolvedValue(merged);
      return merged;
    });
    const onSaved=vi.fn();render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={onSaved}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(screen.getByRole("button",{name:"Select"}));
    fireEvent.click(screen.getByRole("checkbox",{name:"Select Jane Doe"}));
    expect(screen.getByRole("button",{name:"Merge…"})).toBeDisabled();
    fireEvent.click(screen.getByRole("checkbox",{name:"Select Newer Person"}));
    fireEvent.click(screen.getByRole("button",{name:"Merge…"}));
    const dialog=screen.getByRole("dialog",{name:"Merge Contacts"});
    fireEvent.change(within(dialog).getByLabelText("Profile to Keep"),{target:{value:jane.id}});
    fireEvent.click(within(dialog).getByRole("button",{name:"Merge 2 contacts"}));
    await waitFor(()=>expect(mailClient.mergeContacts).toHaveBeenCalledWith(jane.id,[newerContact.id]));
    await waitFor(()=>expect(mailClient.contactTimeline).toHaveBeenCalledTimes(2));
    await waitFor(()=>expect(mailClient.contactFiles).toHaveBeenCalledTimes(2));
    expect(onSaved).toHaveBeenCalledOnce();
    expect(mailClient.listContactGroups).toHaveBeenCalledTimes(2);
    expect(mailClient.listKeepInTouch).toHaveBeenCalledTimes(2);
    expect(screen.queryByRole("dialog",{name:"Merge Contacts"})).not.toBeInTheDocument();
  });

  it("requires selecting only saved profiles before merging",async()=>{
    const derived={...newerContact,id:"derived:newer@example.com"};
    vi.mocked(mailClient.listContactProfiles).mockResolvedValue([jane,derived]);
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(screen.getByRole("button",{name:"Select"}));
    fireEvent.click(screen.getByRole("checkbox",{name:"Select Jane Doe"}));
    fireEvent.click(screen.getByRole("checkbox",{name:"Select Newer Person"}));
    expect(screen.getByRole("button",{name:"Merge…"})).toBeDisabled();
    expect(mailClient.mergeContacts).not.toHaveBeenCalled();
  });

  it("preserves profile edits by requiring save or discard before importing or merging",async()=>{
    vi.mocked(mailClient.listContactProfiles).mockResolvedValue([jane,newerContact]);
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(screen.getByRole("button",{name:"Select"}));
    fireEvent.click(screen.getByRole("checkbox",{name:"Select Jane Doe"}));
    fireEvent.click(screen.getByRole("checkbox",{name:"Select Newer Person"}));
    expect(screen.getByRole("button",{name:"Merge…"})).toBeEnabled();
    fireEvent.click(screen.getByRole("button",{name:"Edit Contact"}));
    fireEvent.change(screen.getByRole("textbox",{name:"Name"}),{target:{value:"Edited Jane"}});
    expect(screen.getByRole("button",{name:"Merge…"})).toBeDisabled();
    fireEvent.click(screen.getByRole("button",{name:"Manage Contacts…"}));
    expect(screen.getByRole("button",{name:"Import CSV or vCard…"})).toBeDisabled();
    expect(screen.getByRole("button",{name:"Export CSV or vCard…"})).toBeEnabled();
    fireEvent.click(within(screen.getByRole("dialog",{name:"Manage contacts"})).getByRole("button",{name:"Close"}));
    expect(screen.getByRole("textbox",{name:"Name"})).toHaveValue("Edited Jane");
  });

  it("clears search and returns focus to the selected contact on Escape",async()=>{
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    const search=screen.getByRole("textbox",{name:"Search Contacts"});
    search.focus();
    fireEvent.change(search,{target:{value:"jane"}});
    await waitFor(()=>expect(mailClient.listContactProfiles).toHaveBeenLastCalledWith("jane",500,undefined));
    const onWindowEscape=vi.fn();
    window.addEventListener("keydown",onWindowEscape);
    try{fireEvent.keyDown(search,{key:"Escape"});}finally{window.removeEventListener("keydown",onWindowEscape);}
    expect(search).toHaveValue("");
    expect(onWindowEscape).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(screen.getByRole("button",{name:/Jane Doe/}));
    await waitFor(()=>expect(mailClient.listContactProfiles).toHaveBeenLastCalledWith("",500,undefined));
  });

  it("turns off inline predictions on the search box so one Escape clears it",async()=>{
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    const search=await screen.findByRole("textbox",{name:"Search Contacts"});
    expect(search).toHaveAttribute("writingsuggestions","false");
    expect(search).toHaveAttribute("autocorrect","off");
  });

  it("leaves the search box on Escape when no contact is selected",async()=>{
    vi.mocked(mailClient.listContactProfiles).mockResolvedValue([]);
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByText(/No contacts found/);
    const search=screen.getByRole("textbox",{name:"Search Contacts"});
    search.focus();
    fireEvent.change(search,{target:{value:"zzz"}});
    fireEvent.keyDown(search,{key:"Escape"});
    expect(search).toHaveValue("");
    expect(document.activeElement).not.toBe(search);
  });

  it("searches sent-to and saved contacts, then saves edited details",async()=>{
    const onSaved=vi.fn();
    installTestShortcuts({focusedPane:"contacts",focusSearch:()=>runWorkspaceCommand("contacts.search")});
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={onSaved}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.keyDown(window,{key:"/"});
    await waitFor(()=>expect(document.activeElement).toBe(screen.getByRole("textbox",{name:"Search Contacts"})));
    const search=screen.getByRole("textbox",{name:"Search Contacts"});
    expect(document.activeElement).toBe(search);
    fireEvent.change(search,{target:{value:"jane"}});
    await waitFor(()=>expect(mailClient.listContactProfiles).toHaveBeenLastCalledWith("jane",500,undefined));
    fireEvent.change(field("Company"),{target:{value:"Acme"}});
    fireEvent.click(screen.getByRole("button",{name:/Save Contact/}));
    await waitFor(()=>expect(mailClient.saveContactProfile).toHaveBeenCalledWith(expect.objectContaining({company:"Acme",location:null,addresses:["jane@example.com"]})));
    await waitFor(()=>expect(onSaved).toHaveBeenCalledOnce());
  });

  it("saves a deliberately cleared location as an empty string", async () => {
    const located = { ...jane, location: "North Office" };
    vi.mocked(mailClient.listContactProfiles).mockResolvedValue([located]);
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(located);
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()} />);
    await screen.findByRole("heading", { name: "Jane Doe" });

    fireEvent.change(field("Location"), { target: { value: "" } });
    fireEvent.click(screen.getByRole("button", { name: /Save Contact/ }));
    await waitFor(() => expect(mailClient.saveContactProfile).toHaveBeenCalledWith(expect.objectContaining({ location: "" })));
  });

  it("resizes the contact list from the divider and persists the width",async()=>{
    const originalInnerWidth=Object.getOwnPropertyDescriptor(window,"innerWidth");
    Object.defineProperty(window,"innerWidth",{value:1600,configurable:true});
    try{
      const {container}=render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      const handle=screen.getByRole("separator",{name:"Resize contact list"});
      expect(handle).toHaveAttribute("aria-controls","contact-list-panel");
      expect(document.getElementById("contact-list-panel")).toHaveAccessibleName("Contact list");
      expect(handle).toHaveAttribute("aria-valuemin","240");
      expect(handle).toHaveAttribute("aria-valuemax","640");
      const body=container.querySelector(".contacts-workspace-body") as HTMLElement;
      const appliedWidth=()=>body.style.getPropertyValue("--contact-list-width");
      expect(appliedWidth()).toBe("400px");

      // The list sits to the left of the handle, so ArrowRight widens it; the
      // handle keeps the keys from reaching the list's own arrow navigation.
      fireEvent.keyDown(handle,{key:"ArrowRight"});
      expect(appliedWidth()).toBe("410px");
      fireEvent.keyDown(handle,{key:"ArrowLeft",shiftKey:true});
      expect(appliedWidth()).toBe("370px");
      fireEvent.keyDown(handle,{key:"Home"});
      expect(appliedWidth()).toBe("240px");
      fireEvent.keyDown(handle,{key:"ArrowLeft"});
      expect(appliedWidth()).toBe("240px");

      handle.setPointerCapture=vi.fn();
      handle.releasePointerCapture=vi.fn();
      fireEvent.pointerDown(handle,{button:0,pointerId:1,clientX:300});
      fireEvent.pointerMove(handle,{pointerId:1,clientX:360});
      expect(appliedWidth()).toBe("300px");
      fireEvent.pointerMove(handle,{pointerId:1,clientX:380});
      expect(appliedWidth()).toBe("320px");
      fireEvent.pointerUp(handle,{pointerId:1,clientX:380});
      await waitFor(()=>expect(localStorage.getItem("threestrands.contactListWidth")).toBe("320"));

      cleanup();
      const remount=render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      const remountedBody=remount.container.querySelector(".contacts-workspace-body") as HTMLElement;
      expect(remountedBody.style.getPropertyValue("--contact-list-width")).toBe("320px");
      fireEvent.dblClick(screen.getByRole("separator",{name:"Resize contact list"}));
      expect(remountedBody.style.getPropertyValue("--contact-list-width")).toBe("400px");
      await waitFor(()=>expect(localStorage.getItem("threestrands.contactListWidth")).toBe("400"));
    }finally{
      if(originalInnerWidth)Object.defineProperty(window,"innerWidth",originalInnerWidth);
    }
  });

  it("edits email addresses as removable badges",async()=>{
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(screen.getByRole("button",{name:"Edit Contact"}));
    const input=screen.getByRole("textbox",{name:"Email Addresses"});
    expect(screen.getByRole("button",{name:"Remove jane@example.com"})).toBeInTheDocument();
    fireEvent.change(input,{target:{value:"jane@work.example.com"}});
    fireEvent.keyDown(input,{key:"Enter"});
    expect(input).toHaveValue("");
    expect(screen.getByRole("button",{name:"Remove jane@work.example.com"})).toBeInTheDocument();
    fireEvent.change(input,{target:{value:"JANE@example.com"}});
    fireEvent.keyDown(input,{key:","});
    expect(screen.getAllByRole("button",{name:/^Remove /})).toHaveLength(2);
    fireEvent.paste(input,{clipboardData:{getData:()=>"one@example.com, two@example.com"}});
    fireEvent.change(input,{target:{value:"typed@example.com"}});
    fireEvent.blur(input);
    fireEvent.click(screen.getByRole("button",{name:"Remove jane@example.com"}));
    fireEvent.keyDown(input,{key:"Backspace"});
    fireEvent.click(screen.getByRole("button",{name:/Save Contact/}));
    await waitFor(()=>expect(mailClient.saveContactProfile).toHaveBeenCalledWith(expect.objectContaining({addresses:["jane@work.example.com","one@example.com","two@example.com"]})));
  });

  it("marks the first address primary and saves another as primary on request",async()=>{
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(screen.getByRole("button",{name:"Edit Contact"}));
    // A single address needs no marker.
    expect(screen.queryByText("Primary")).not.toBeInTheDocument();
    const input=screen.getByRole("textbox",{name:"Email Addresses"});
    fireEvent.change(input,{target:{value:"jane@work.example.com"}});
    fireEvent.keyDown(input,{key:"Enter"});
    expect(screen.getByText("Primary").closest(".recipient-chip")).toHaveTextContent("jane@example.com");
    expect(screen.queryByRole("button",{name:"Make jane@example.com primary"})).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button",{name:"Make jane@work.example.com primary"}));
    expect(screen.getByText("Primary").closest(".recipient-chip")).toHaveTextContent("jane@work.example.com");
    expect(screen.getByRole("region",{name:"Save changes"})).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button",{name:/Save Contact/}));
    await waitFor(()=>expect(mailClient.saveContactProfile).toHaveBeenCalledWith(expect.objectContaining({addresses:["jane@work.example.com","jane@example.com"]})));
  });

  it("copies an address from its badge and reports clipboard failures",async()=>{
    const writeText=vi.fn().mockResolvedValueOnce(undefined).mockRejectedValueOnce(new Error("denied"));
    Object.defineProperty(navigator,"clipboard",{value:{writeText},configurable:true});
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(screen.getByRole("button",{name:"Edit Contact"}));
    fireEvent.click(screen.getByRole("button",{name:"Copy jane@example.com"}));
    expect(await screen.findByRole("button",{name:"Copied jane@example.com"})).toBeInTheDocument();
    expect(writeText).toHaveBeenCalledWith("jane@example.com");
    fireEvent.click(screen.getByRole("button",{name:"Copied jane@example.com"}));
    expect(await screen.findByRole("status")).toHaveTextContent("Could not copy email address");
    expect(screen.getByRole("button",{name:"Copy jane@example.com"})).toBeInTheDocument();
  });

  it("copies an address in read mode without starting to edit, and reports clipboard failures",async()=>{
    const writeText=vi.fn().mockResolvedValueOnce(undefined).mockRejectedValueOnce(new Error("denied"));
    Object.defineProperty(navigator,"clipboard",{value:{writeText},configurable:true});
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(screen.getByRole("button",{name:"Copy jane@example.com"}));
    expect(await screen.findByRole("button",{name:"Copied jane@example.com"})).toBeInTheDocument();
    expect(writeText).toHaveBeenCalledWith("jane@example.com");
    expect(screen.queryByRole("region",{name:"Save changes"})).not.toBeInTheDocument();
    expect(screen.queryByRole("textbox",{name:"Email Addresses"})).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button",{name:"Copied jane@example.com"}));
    expect(await screen.findByRole("status")).toHaveTextContent("Could not copy email address");
    expect(screen.getByRole("button",{name:"Copy jane@example.com"})).toBeInTheDocument();
    expect(screen.queryByRole("region",{name:"Save changes"})).not.toBeInTheDocument();
  });

  it("edits links as removable badges without splitting URL punctuation",async()=>{
    const existing="https://example.com/path?a=1,2;b=3";
    const linked={...jane,links:[existing]};
    vi.mocked(mailClient.listContactProfiles).mockResolvedValue([linked]);
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(linked);
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(screen.getByRole("button",{name:"Edit Contact"}));
    const input=screen.getByRole("textbox",{name:"Links"});
    expect(screen.getByRole("button",{name:`Remove ${existing}`})).toBeInTheDocument();

    fireEvent.change(input,{target:{value:"https://second.example/a,b;c"}});
    fireEvent.keyDown(input,{key:"Enter"});
    expect(input).toHaveValue("");
    expect(screen.getByRole("button",{name:"Remove https://second.example/a,b;c"})).toBeInTheDocument();
    fireEvent.paste(input,{clipboardData:{getData:()=>"https://third.example/one\nhttps://fourth.example/two"}});
    fireEvent.change(input,{target:{value:existing}});
    fireEvent.blur(input);
    expect(screen.getAllByRole("button",{name:/^Remove https:/})).toHaveLength(4);
    fireEvent.click(screen.getByRole("button",{name:`Remove ${existing}`}));
    fireEvent.change(input,{target:{value:"https://fifth.example/last"}});
    fireEvent.blur(input);
    fireEvent.click(screen.getByRole("button",{name:/Save Contact/}));
    await waitFor(()=>expect(mailClient.saveContactProfile).toHaveBeenCalledWith(expect.objectContaining({links:["https://second.example/a,b;c","https://third.example/one","https://fourth.example/two","https://fifth.example/last"]})));
  });

  it("copies a link from its badge and reports clipboard failures",async()=>{
    const link="https://example.com/profile";
    const linked={...jane,links:[link]};
    vi.mocked(mailClient.listContactProfiles).mockResolvedValue([linked]);
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(linked);
    const writeText=vi.fn().mockResolvedValueOnce(undefined).mockRejectedValueOnce(new Error("denied"));
    Object.defineProperty(navigator,"clipboard",{value:{writeText},configurable:true});
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(screen.getByRole("button",{name:"Edit Contact"}));
    fireEvent.click(screen.getByRole("button",{name:`Copy ${link}`}));
    expect(await screen.findByRole("button",{name:`Copied ${link}`})).toBeInTheDocument();
    expect(writeText).toHaveBeenCalledWith(link);
    fireEvent.click(screen.getByRole("button",{name:`Copied ${link}`}));
    expect(await screen.findByRole("status")).toHaveTextContent("Could not copy link");
    expect(screen.getByRole("button",{name:`Copy ${link}`})).toBeInTheDocument();
  });

  it("uses the shared header buttons and segmented view switch",async()=>{
    const {container}=render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    expectSharedButtons(container.querySelector(".contacts-header")!);
    expect(screen.getByRole("button",{name:"New Contact"})).toHaveClass("btn");
    expect(screen.getByRole("button",{name:"New Group"})).toHaveClass("btn");
    expect(within(container.querySelector(".contacts-header-actions") as HTMLElement).getAllByRole("button").map(button=>button.textContent)).toEqual(["Manage Contacts…","New Group","New Contact"]);
    const views=screen.getByRole("tablist",{name:"Contact Views"});
    expect(views).toHaveClass("segmented");
    expectSharedButtons(views);
  });

  it("shows the selected account and scopes contacts, history, and enrichment",async()=>{
    localStorage.setItem("threestrands.settings.ai.provider","openai");
    localStorage.setItem("threestrands.settings.ai.features",JSON.stringify({contactEnrichment:true}));
    const onOpenThread=vi.fn();
    vi.mocked(mailClient.getContactProfile).mockResolvedValue({...jane,sentCount:20,receivedCount:20});
    vi.mocked(mailClient.contactTimeline).mockResolvedValue([{threadId:"work-thread",accountId:"work@example.com",contactEmail:"jane@example.com",subject:"Project",snippet:"Kickoff notes attached",sentAt:"2026-09-20T00:00:00Z",labels:[]}]);
    render(<ContactsWorkspace accountId="work@example.com" onOpenThread={onOpenThread} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    expect(screen.getByText("work@example.com")).toBeInTheDocument();
    expect(mailClient.listContactProfiles).toHaveBeenCalledWith("",500,"work@example.com");
    expect(mailClient.contactTimeline).toHaveBeenCalledWith(jane.id,0,20,"work@example.com");
    // The row shows what was said; every row is with this person, so the address would repeat.
    expect(screen.getByRole("button",{name:/Project/})).toHaveTextContent("Kickoff notes attached");
    expect(screen.getByText(/^3 sent · 2 received/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button",{name:/Project/}));
    expect(onOpenThread).toHaveBeenCalledWith("work-thread");
    fireEvent.click(await screen.findByRole("button",{name:/Enhance With AI/}));
    await waitFor(()=>expect(mailClient.enrichContact).toHaveBeenCalledWith(jane.id,"openai","gpt-4o",null,["company","phone","location","bio","link"],false,"work@example.com","default"));
  });

  it("does not confirm a contact save that failed",async()=>{
    const onSaved=vi.fn();
    vi.mocked(mailClient.saveContactProfile).mockRejectedValueOnce(new Error("Could not save contact"));
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={onSaved}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.change(field("Company"),{target:{value:"Acme"}});
    fireEvent.click(screen.getByRole("button",{name:/Save Contact/}));
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not save contact");
    expect(screen.getByRole("region",{name:"Save changes"})).toHaveTextContent("Unsaved changes");
    expect(screen.getByLabelText("Company")).toHaveValue("Acme");
    expect(screen.getByRole("textbox",{name:"Name"})).toBeInTheDocument();
    expect(onSaved).not.toHaveBeenCalled();
  });

  it("offers Save only while profile fields differ from the saved profile",async()=>{
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    expect(screen.queryByRole("region",{name:"Save changes"})).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button",{name:"Edit Contact"}));
    expect(screen.getByRole("region",{name:"Save changes"})).toHaveTextContent("Editing");
    expect(screen.getByRole("button",{name:/Save Contact/})).toBeDisabled();
    fireEvent.change(screen.getByLabelText("Role"),{target:{value:"CEO"}});
    expect(screen.getByRole("region",{name:"Save changes"})).toHaveTextContent("Unsaved changes");
    fireEvent.change(screen.getByLabelText("Role"),{target:{value:"Founder"}});
    expect(screen.getByRole("region",{name:"Save changes"})).toHaveTextContent("Editing");
    expect(screen.queryByRole("button",{name:"Discard"})).not.toBeInTheDocument();
    fireEvent.change(screen.getByLabelText("Role"),{target:{value:"CEO"}});
    fireEvent.click(screen.getByRole("button",{name:"Discard"}));
    expect(screen.getByRole("heading",{name:"Jane Doe"})).toBeInTheDocument();
    expect(screen.getByText("Founder")).toBeInTheDocument();
    expect(screen.queryByRole("region",{name:"Save changes"})).not.toBeInTheDocument();
    expect(mailClient.saveContactProfile).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button",{name:"Edit Contact"}));
    fireEvent.change(screen.getByLabelText("Role"),{target:{value:"CEO"}});
    fireEvent.click(screen.getByRole("button",{name:/Save Contact/}));
    await waitFor(()=>expect(mailClient.saveContactProfile).toHaveBeenCalledWith(expect.objectContaining({role:"CEO"})));
    await waitFor(()=>expect(screen.queryByRole("region",{name:"Save changes"})).not.toBeInTheDocument());
  });

  it("disables New Contact and New Group while a profile has unsaved edits, like their shortcuts",async()=>{
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(screen.getByRole("button",{name:"Edit Contact"}));
    expect(screen.getByRole("button",{name:"New Contact"})).toBeEnabled();
    fireEvent.change(screen.getByLabelText("Role"),{target:{value:"CEO"}});
    expect(screen.getByRole("button",{name:"New Contact"})).toBeDisabled();
    expect(screen.getByRole("button",{name:"New Group"})).toBeDisabled();
    fireEvent.click(screen.getByRole("button",{name:"Discard"}));
    expect(screen.getByRole("button",{name:"New Contact"})).toBeEnabled();
    expect(screen.getByRole("button",{name:"New Group"})).toBeEnabled();
  });

  it("offers Save Contact as a command only while editing",async()=>{
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    expect(workspaceCommandAvailable("contacts.save")).toBe(false);
    fireEvent.click(screen.getByRole("button",{name:"Edit Contact"}));
    expect(workspaceCommandAvailable("contacts.save")).toBe(true);
    fireEvent.click(screen.getByRole("button",{name:"Done"}));
    expect(workspaceCommandAvailable("contacts.save")).toBe(false);
  });

  it("cycles views through workspace commands, asking the app when controlled",async()=>{
    const onViewChange=vi.fn();
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()} view="all" onViewChange={onViewChange}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    expect(workspaceCommandAvailable("contacts.nextView")).toBe(true);
    expect(workspaceCommandAvailable("contacts.previousView")).toBe(true);
    act(()=>runWorkspaceCommand("contacts.nextView"));
    expect(onViewChange).toHaveBeenCalledWith("keepInTouch");
    act(()=>runWorkspaceCommand("contacts.previousView"));
    expect(onViewChange).toHaveBeenCalledWith("groups");
    // The controlled prop still owns the view until the app moves it.
    expect(screen.getByRole("tab",{name:"All Contacts"})).toHaveAttribute("aria-selected","true");
  });

  it("cycles views locally when uncontrolled",async()=>{
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    act(()=>runWorkspaceCommand("contacts.nextView"));
    expect(screen.getByRole("tab",{name:/Keep in Touch/})).toHaveAttribute("aria-selected","true");
    act(()=>runWorkspaceCommand("contacts.previousView"));
    expect(screen.getByRole("tab",{name:"All Contacts"})).toHaveAttribute("aria-selected","true");
  });

  it("does not offer Save for a favorite change, which saves on its own",async()=>{
    vi.mocked(mailClient.saveContactProfile).mockImplementation(async request=>({...jane,favorite:request.favorite}));
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(screen.getByRole("button",{name:"Favorite Contact"}));
    await waitFor(()=>expect(screen.getByRole("button",{name:"Favorite Contact"})).toHaveAttribute("aria-pressed","true"));
    expect(screen.queryByRole("region",{name:"Save changes"})).not.toBeInTheDocument();
  });

  it("opens a new contact in a dialog with the create fields and cancels without saving",async()=>{
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    fireEvent.click(screen.getByRole("button",{name:/New Contact/}));
    const dialog=screen.getByRole("dialog",{name:"New Contact"});
    expect(within(dialog).getByLabelText("Name")).toBeInTheDocument();
    expect(within(dialog).getByRole("textbox",{name:"Email Addresses"})).toBeInTheDocument();
    expect(within(dialog).getByLabelText("Role")).toBeInTheDocument();
    expect(within(dialog).getByLabelText("Company")).toBeInTheDocument();
    expect(within(dialog).getByLabelText("Phone")).toBeInTheDocument();
    expectPrimaryActionLast(within(dialog).getByRole("button",{name:"Save Contact"}).parentElement!);
    fireEvent.click(within(dialog).getByRole("button",{name:"Cancel"}));
    expect(screen.queryByRole("dialog",{name:"New Contact"})).not.toBeInTheDocument();
    expect(screen.getByRole("heading",{name:"Jane Doe"})).toBeInTheDocument();
  });

  it("keeps a new contact open when the first list load finishes after New Contact",async()=>{
    let finishLoad:(profiles:ContactProfile[])=>void=()=>{};
    vi.mocked(mailClient.listContactProfiles).mockImplementationOnce(()=>new Promise(resolve=>{finishLoad=resolve;}));
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    fireEvent.click(screen.getByRole("button",{name:/New Contact/}));
    const dialog=screen.getByRole("dialog",{name:"New Contact"});
    fireEvent.change(within(dialog).getByLabelText("Name"),{target:{value:"Primary Person"}});
    await waitFor(()=>expect(mailClient.listContactProfiles).toHaveBeenCalled());
    finishLoad([jane]);
    await waitFor(()=>expect(mailClient.getContactProfile).toHaveBeenCalledWith(jane.id));
    await new Promise(resolve=>setTimeout(resolve,0));
    expect(screen.getByRole("dialog",{name:"New Contact"})).toBeInTheDocument();
    expect(within(dialog).getByLabelText("Name")).toHaveValue("Primary Person");
  });

  it("collapses empty optional fields behind Add buttons and shows filled ones",async()=>{
    const filled={...jane,company:"Acme",notes:"Met at the conference"};
    vi.mocked(mailClient.listContactProfiles).mockResolvedValue([filled]);
    vi.mocked(mailClient.getContactProfile).mockResolvedValue(filled);
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Jane Doe"});
    const details=screen.getByRole("region",{name:"Contact details"});
    expect(within(details).getByText("Acme")).toBeInTheDocument();
    expect(within(details).getByText("Met at the conference")).toBeInTheDocument();
    for(const label of ["Phone","Location","Birthday","About"])expect(screen.queryByText(label,{selector:".contact-read-field-label"})).not.toBeInTheDocument();
    expect(screen.queryByLabelText("Company")).not.toBeInTheDocument();
    expect(screen.queryByRole("textbox",{name:"Links"})).not.toBeInTheDocument();
    expect(screen.queryByRole("textbox",{name:"Name"})).not.toBeInTheDocument();
    expect(screen.queryByRole("button",{name:"Add company"})).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button",{name:"Add location"}));
    expect(document.activeElement).toBe(screen.getByLabelText("Location"));
    expect(screen.queryByRole("button",{name:"Add location"})).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button",{name:"Add links"}));
    expect(document.activeElement).toBe(screen.getByRole("textbox",{name:"Links"}));

    // Clearing a saved value keeps its field open so the edit can be saved.
    fireEvent.change(screen.getByLabelText("Company"),{target:{value:""}});
    expect(screen.getByLabelText("Company")).toHaveValue("");
  });

  it("closes fields revealed for one contact when another is opened",async()=>{
    vi.mocked(mailClient.listContactProfiles).mockResolvedValue([newerContact,jane]);
    vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>id===jane.id?jane:newerContact);
    render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
    await screen.findByRole("heading",{name:"Newer Person"});
    fireEvent.click(screen.getByRole("button",{name:"Add about"}));
    expect(screen.getByLabelText("About")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button",{name:/Jane Doe/}));
    await screen.findByRole("heading",{name:"Jane Doe"});
    expect(screen.queryByLabelText("About")).not.toBeInTheDocument();
  });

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

    fireEvent.click(screen.getAllByRole("button",{name:"Use suggestion"})[0]);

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

  describe("profile edit mode",()=>{
    it("renders the profile as text with no form controls, and single-key navigation still works after clicking it",async()=>{
      vi.mocked(mailClient.listContactProfiles).mockResolvedValue([jane,newerContact]);
      vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>id===newerContact.id?newerContact:jane);
      installTestShortcuts({focusedPane:"contacts"});
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      const details=screen.getByRole("region",{name:"Contact details"});
      expect(details.querySelectorAll("input,textarea,select,[contenteditable]")).toHaveLength(0);
      fireEvent.click(within(details).getByText(/3 sent/));
      expect(screen.queryByRole("textbox",{name:"Name"})).not.toBeInTheDocument();
      fireEvent.keyDown(window,{key:"k"});
      expect(screen.getByRole("button",{name:/Newer Person/})).toHaveAttribute("aria-pressed","true");
      await screen.findByRole("heading",{name:"Newer Person"});
    });

    it("enters edit mode from the Edit button, a field click, an Add button, and Enter on a row, focusing the right field",async()=>{
      const filled={...jane,company:"Acme"};
      vi.mocked(mailClient.listContactProfiles).mockResolvedValue([filled,newerContact]);
      vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>id===newerContact.id?newerContact:filled);
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      const edit=screen.getByRole("button",{name:"Edit Contact"});
      expect(edit).toHaveAttribute("title","Edit Contact (Enter)");
      expect(edit).toHaveAttribute("aria-keyshortcuts","Enter");
      fireEvent.click(edit);
      expect(document.activeElement).toBe(screen.getByRole("textbox",{name:"Name"}));
      fireEvent.keyDown(screen.getByRole("textbox",{name:"Name"}),{key:"Escape"});
      await waitFor(()=>expect(document.activeElement).toBe(screen.getByRole("button",{name:"Edit Contact"})));
      const details=screen.getByRole("region",{name:"Contact details"});
      fireEvent.click(within(details).getByText("Acme"));
      expect(document.activeElement).toBe(screen.getByLabelText("Company"));
      fireEvent.keyDown(screen.getByLabelText("Company"),{key:"Escape"});
      fireEvent.click(screen.getByRole("button",{name:"Add phone"}));
      expect(document.activeElement).toBe(screen.getByLabelText("Phone"));
      fireEvent.keyDown(screen.getByLabelText("Phone"),{key:"Escape"});
      const row=screen.getByRole("button",{name:/Newer Person/});
      row.focus();
      fireEvent.keyDown(row,{key:"Enter"});
      expect(row).toHaveAttribute("aria-pressed","true");
      await waitFor(()=>expect(document.activeElement).toBe(screen.getByRole("textbox",{name:"Name"})));
      expect(screen.getByRole("textbox",{name:"Name"})).toHaveValue("Newer Person");
    });

    it("returns focus to the list row when Escape leaves an edit entered with Enter on the row",async()=>{
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      const row=screen.getByRole("button",{name:/Jane Doe/});
      row.focus();
      fireEvent.keyDown(row,{key:"Enter"});
      const name=screen.getByRole("textbox",{name:"Name"});
      expect(document.activeElement).toBe(name);
      fireEvent.keyDown(name,{key:"Escape"});
      await waitFor(()=>expect(document.activeElement).toBe(screen.getByRole("button",{name:/Jane Doe/})));
      expect(screen.queryByRole("textbox",{name:"Name"})).not.toBeInTheDocument();
    });

    it("asks before discarding on Escape while dirty; Keep Editing and a second Escape return to the field",async()=>{
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      const details=screen.getByRole("region",{name:"Contact details"});
      fireEvent.click(within(details).getByText("Founder"));
      const role=screen.getByLabelText("Role");
      expect(document.activeElement).toBe(role);
      fireEvent.change(role,{target:{value:"CEO"}});
      fireEvent.keyDown(role,{key:"Escape"});
      expect(screen.getByText("Discard unsaved changes?")).toBeInTheDocument();
      await waitFor(()=>expect(document.activeElement).toBe(screen.getByRole("button",{name:"Keep Editing"})));
      fireEvent.keyDown(screen.getByRole("button",{name:"Keep Editing"}),{key:"Escape"});
      expect(screen.queryByText("Discard unsaved changes?")).not.toBeInTheDocument();
      await waitFor(()=>expect(document.activeElement).toBe(role));
      expect(role).toHaveValue("CEO");
      fireEvent.keyDown(role,{key:"Escape"});
      fireEvent.click(screen.getByRole("button",{name:"Keep Editing"}));
      await waitFor(()=>expect(document.activeElement).toBe(role));
      fireEvent.keyDown(role,{key:"Escape"});
      expect(screen.getByText("Discard unsaved changes?")).toBeInTheDocument();
      fireEvent.click(screen.getByRole("button",{name:"Discard"}));
      expect(screen.queryByRole("textbox",{name:"Name"})).not.toBeInTheDocument();
      expect(within(details).getByText("Founder")).toBeInTheDocument();
      await waitFor(()=>expect(document.activeElement).toBe(screen.getByRole("button",{name:"Edit Contact"})));
    });

    it("saves through contacts.save only inside edit mode",async()=>{
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      act(()=>runWorkspaceCommand("contacts.save"));
      expect(mailClient.saveContactProfile).not.toHaveBeenCalled();
      fireEvent.click(screen.getByRole("button",{name:"Edit Contact"}));
      fireEvent.change(screen.getByRole("textbox",{name:"Name"}),{target:{value:"Via Command"}});
      act(()=>runWorkspaceCommand("contacts.save"));
      await waitFor(()=>expect(mailClient.saveContactProfile).toHaveBeenCalledWith(expect.objectContaining({displayName:"Via Command"})));
      await waitFor(()=>expect(screen.getByRole("heading",{name:"Via Command"})).toBeInTheDocument());
    });

    it("does not send a draft when Mod+Enter saves a contact",async()=>{
      const sendDraft=vi.fn();
      installTestShortcuts({focusedPane:"contacts",composerActive:true,sendDraft});
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      fireEvent.click(screen.getByRole("button",{name:"Edit Contact"}));
      const name=screen.getByRole("textbox",{name:"Name"});
      fireEvent.change(name,{target:{value:"Edited Jane"}});
      fireEvent.keyDown(name,{key:"Enter",ctrlKey:true});
      await waitFor(()=>expect(mailClient.saveContactProfile).toHaveBeenCalledWith(expect.objectContaining({displayName:"Edited Jane"})));
      expect(sendDraft).not.toHaveBeenCalled();
    });

    it("leaves edit mode when another contact is selected while clean",async()=>{
      vi.mocked(mailClient.listContactProfiles).mockResolvedValue([jane,newerContact]);
      vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>id===newerContact.id?newerContact:jane);
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      fireEvent.click(screen.getByRole("button",{name:"Edit Contact"}));
      expect(screen.getByRole("textbox",{name:"Name"})).toBeInTheDocument();
      fireEvent.click(screen.getByRole("button",{name:/Newer Person/}));
      await screen.findByRole("heading",{name:"Newer Person"});
      expect(screen.queryByRole("textbox",{name:"Name"})).not.toBeInTheDocument();
      expect(screen.queryByRole("region",{name:"Save changes"})).not.toBeInTheDocument();
      expect(screen.queryByText("Discard unsaved changes?")).not.toBeInTheDocument();
    });

    const twoContacts=()=>{
      vi.mocked(mailClient.listContactProfiles).mockResolvedValue([jane,newerContact]);
      vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>id===newerContact.id?newerContact:jane);
    };
    const dirtyJane=async()=>{
      await screen.findByRole("heading",{name:"Jane Doe"});
      fireEvent.click(screen.getByRole("button",{name:"Edit Contact"}));
      const name=screen.getByRole("textbox",{name:"Name"});
      fireEvent.change(name,{target:{value:"Edited Jane"}});
      return name;
    };
    const discardClean=async(fieldElement:HTMLElement)=>{
      fireEvent.keyDown(fieldElement,{key:"Escape"});
      fireEvent.click(screen.getByRole("button",{name:"Discard"}));
    };

    it("asks before switching contacts by row click while dirty; Keep Editing stays, Discard proceeds",async()=>{
      twoContacts();
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      const name=await dirtyJane();
      fireEvent.click(screen.getByRole("button",{name:/Newer Person/}));
      expect(screen.getByText("Discard unsaved changes?")).toBeInTheDocument();
      expect(name).toHaveValue("Edited Jane");
      fireEvent.click(screen.getByRole("button",{name:"Keep Editing"}));
      await waitFor(()=>expect(document.activeElement).toBe(name));
      expect(screen.queryByText("Discard unsaved changes?")).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole("button",{name:/Newer Person/}));
      expect(screen.getByText("Discard unsaved changes?")).toBeInTheDocument();
      fireEvent.click(screen.getByRole("button",{name:"Discard"}));
      await screen.findByRole("heading",{name:"Newer Person"});
      expect(screen.queryByRole("textbox",{name:"Name"})).not.toBeInTheDocument();
    });

    it("asks before switching contacts with k while dirty, and Discard proceeds",async()=>{
      twoContacts();
      installTestShortcuts({focusedPane:"contacts"});
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      const name=await dirtyJane();
      screen.getByRole("button",{name:/Newer Person/}).focus();
      fireEvent.keyDown(window,{key:"k"});
      expect(screen.getByText("Discard unsaved changes?")).toBeInTheDocument();
      expect(name).toHaveValue("Edited Jane");
      fireEvent.click(screen.getByRole("button",{name:"Discard"}));
      await screen.findByRole("heading",{name:"Newer Person"});
      expect(screen.queryByRole("textbox",{name:"Name"})).not.toBeInTheDocument();
    });

    it("asks before entering edit mode on another row with Enter while dirty, and Discard proceeds into edit mode",async()=>{
      twoContacts();
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await dirtyJane();
      const row=screen.getByRole("button",{name:/Newer Person/});
      row.focus();
      fireEvent.keyDown(row,{key:"Enter"});
      expect(screen.getByText("Discard unsaved changes?")).toBeInTheDocument();
      expect(screen.getByRole("textbox",{name:"Name"})).toHaveValue("Edited Jane");
      fireEvent.click(screen.getByRole("button",{name:"Keep Editing"}));
      await waitFor(()=>expect(document.activeElement).toBe(screen.getByRole("textbox",{name:"Name"})));
      row.focus();
      fireEvent.keyDown(row,{key:"Enter"});
      fireEvent.click(screen.getByRole("button",{name:"Discard"}));
      await waitFor(()=>expect(screen.getByRole("textbox",{name:"Name"})).toHaveValue("Newer Person"));
      expect(document.activeElement).toBe(screen.getByRole("textbox",{name:"Name"}));
      expect(row).toHaveAttribute("aria-pressed","true");
      fireEvent.keyDown(screen.getByRole("textbox",{name:"Name"}),{key:"Escape"});
      await screen.findByRole("heading",{name:"Newer Person"});
      expect(screen.queryByRole("textbox",{name:"Name"})).not.toBeInTheDocument();
    });

    it("asks before changing the Contacts view while dirty; Discard proceeds",async()=>{
      twoContacts();
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      const name=await dirtyJane();
      fireEvent.click(screen.getByRole("tab",{name:"Groups"}));
      expect(screen.getByText("Discard unsaved changes?")).toBeInTheDocument();
      expect(screen.getByRole("tab",{name:"All Contacts"})).toHaveAttribute("aria-selected","true");
      expect(name).toHaveValue("Edited Jane");
      fireEvent.click(screen.getByRole("button",{name:"Keep Editing"}));
      await waitFor(()=>expect(document.activeElement).toBe(name));
      fireEvent.click(screen.getByRole("tab",{name:"Groups"}));
      fireEvent.click(screen.getByRole("button",{name:"Discard"}));
      await waitFor(()=>expect(screen.getByRole("tab",{name:"Groups"})).toHaveAttribute("aria-selected","true"));
      expect(screen.queryByRole("textbox",{name:"Name"})).not.toBeInTheDocument();
    });

    it("keeps the editing contact selected when a search filters it out while dirty",async()=>{
      vi.mocked(mailClient.listContactProfiles).mockImplementation(async(query?:string)=>[jane,newerContact].filter(item=>(item.displayName??"").toLocaleLowerCase().includes((query??"").trim().toLocaleLowerCase())));
      vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>id===newerContact.id?newerContact:jane);
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      const name=await dirtyJane();
      fireEvent.change(screen.getByLabelText("Search Contacts"),{target:{value:"newer"}});
      await waitFor(()=>expect(mailClient.listContactProfiles).toHaveBeenCalledWith("newer",500,undefined));
      expect(name).toHaveValue("Edited Jane");
      expect(screen.queryByText("Discard unsaved changes?")).not.toBeInTheDocument();
      expect(screen.getByRole("region",{name:"Save changes"})).toBeVisible();
      fireEvent.change(screen.getByLabelText("Search Contacts"),{target:{value:""}});
      await waitFor(()=>expect(screen.getByRole("button",{name:/Jane Doe/})).toHaveAttribute("aria-pressed","true"));
      expect(name).toHaveValue("Edited Jane");
      await discardClean(name);
    });

    it("restores a dirty edit on remount, with revealed fields and active field, without moving focus",async()=>{
      twoContacts();
      const first=render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await dirtyJane();
      fireEvent.click(screen.getByRole("button",{name:"Add phone"}));
      const phone=screen.getByLabelText("Phone");
      fireEvent.change(phone,{target:{value:"+1 555 0100"}});
      phone.focus();
      first.unmount();
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await waitFor(()=>expect(screen.getByRole("textbox",{name:"Name"})).toHaveValue("Edited Jane"));
      expect(screen.getByLabelText("Phone")).toHaveValue("+1 555 0100");
      expect(screen.getByRole("region",{name:"Save changes"})).toBeVisible();
      expect(screen.getByText("Unsaved changes")).toBeInTheDocument();
      expect(document.activeElement).toBe(document.body);
      const restoredPhone=screen.getByLabelText("Phone");
      fireEvent.keyDown(restoredPhone,{key:"Escape"});
      fireEvent.click(screen.getByRole("button",{name:"Keep Editing"}));
      await waitFor(()=>expect(document.activeElement).toBe(restoredPhone));
      await discardClean(restoredPhone);
    });

    it("restores nothing on remount after unmounting a clean edit",async()=>{
      twoContacts();
      const first=render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      fireEvent.click(screen.getByRole("button",{name:"Edit Contact"}));
      expect(screen.getByRole("textbox",{name:"Name"})).toBeInTheDocument();
      first.unmount();
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      expect(screen.queryByRole("textbox",{name:"Name"})).not.toBeInTheDocument();
      expect(screen.queryByRole("region",{name:"Save changes"})).not.toBeInTheDocument();
    });

    it("lets an explicit open request win over the stash, then restores the stash when its contact is next selected",async()=>{
      twoContacts();
      const first=render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await dirtyJane();
      first.unmount();
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()} initialContactId={newerContact.id}/>);
      await screen.findByRole("heading",{name:"Newer Person"});
      expect(screen.queryByRole("textbox",{name:"Name"})).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole("button",{name:/Jane Doe/}));
      await waitFor(()=>expect(screen.getByRole("textbox",{name:"Name"})).toHaveValue("Edited Jane"));
      expect(screen.getByRole("region",{name:"Save changes"})).toBeVisible();
      await discardClean(screen.getByRole("textbox",{name:"Name"}));
    });

    it("clears the stash on Save",async()=>{
      twoContacts();
      const first=render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await dirtyJane();
      first.unmount();
      const second=render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await waitFor(()=>expect(screen.getByRole("textbox",{name:"Name"})).toHaveValue("Edited Jane"));
      fireEvent.click(screen.getByRole("button",{name:"Save Contact"}));
      await waitFor(()=>expect(mailClient.saveContactProfile).toHaveBeenCalledWith(expect.objectContaining({displayName:"Edited Jane"})));
      second.unmount();
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      expect(screen.queryByRole("textbox",{name:"Name"})).not.toBeInTheDocument();
    });

    it("clears the stash on Discard",async()=>{
      twoContacts();
      const first=render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      const name=await dirtyJane();
      first.unmount();
      const second=render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      const restored=await screen.findByRole("textbox",{name:"Name"});
      expect(restored).toHaveValue("Edited Jane");
      await discardClean(restored);
      await screen.findByRole("heading",{name:"Jane Doe"});
      expect(name).toBeTruthy();
      second.unmount();
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      expect(screen.queryByRole("textbox",{name:"Name"})).not.toBeInTheDocument();
    });

    it("drops a stashed contact that no longer exists",async()=>{
      twoContacts();
      const first=render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await dirtyJane();
      first.unmount();
      vi.mocked(mailClient.listContactProfiles).mockResolvedValue([newerContact]);
      vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>id===newerContact.id?newerContact:null);
      const second=render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      expect(await screen.findByText("Select a contact to see their details")).toBeVisible();
      expect(screen.queryByRole("textbox",{name:"Name"})).not.toBeInTheDocument();
      second.unmount();
      twoContacts();
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      expect(screen.queryByRole("textbox",{name:"Name"})).not.toBeInTheDocument();
    });

    it("keeps a hidden dirty edit when a group member is opened, and restores it on return",async()=>{
      twoContacts();
      const board:ContactGroup={id:"group-board",name:"Board",memberIds:[jane.id,newerContact.id],createdAt:"2026-10-01T00:00:00Z",updatedAt:"2026-10-01T00:00:00Z"};
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([board]);
      const first=render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await dirtyJane();
      first.unmount();
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()} initialView="groups"/>);
      const members=await screen.findByRole("region",{name:"Members"});
      fireEvent.click(await within(members).findByRole("button",{name:/Newer Person.*newer@example.com/}));
      await screen.findByRole("heading",{name:"Newer Person"});
      expect(screen.queryByRole("textbox",{name:"Name"})).not.toBeInTheDocument();
      fireEvent.click(await screen.findByRole("button",{name:/Jane Doe/}));
      await waitFor(()=>expect(screen.getByRole("textbox",{name:"Name"})).toHaveValue("Edited Jane"));
      await discardClean(screen.getByRole("textbox",{name:"Name"}));
    });

    it("reverts an external controlled view change while dirty and asks, then Discard proceeds",async()=>{
      twoContacts();
      const onViewChange=vi.fn();
      const props={onOpenThread:vi.fn(),onSaved:vi.fn(),onViewChange};
      const {rerender}=render(<ContactsWorkspace {...props} view="all"/>);
      const name=await dirtyJane();
      rerender(<ContactsWorkspace {...props} view="groups"/>);
      expect(onViewChange).toHaveBeenCalledWith("all");
      rerender(<ContactsWorkspace {...props} view="all"/>);
      expect(screen.getByText("Discard unsaved changes?")).toBeInTheDocument();
      expect(name).toHaveValue("Edited Jane");
      fireEvent.click(screen.getByRole("button",{name:"Discard"}));
      expect(onViewChange).toHaveBeenCalledWith("groups");
      rerender(<ContactsWorkspace {...props} view="groups"/>);
      expect(screen.getByRole("tab",{name:"Groups"})).toHaveAttribute("aria-selected","true");
      expect(screen.queryByRole("textbox",{name:"Name"})).not.toBeInTheDocument();
    });

    it("creates a contact from the dialog, selects it in read mode, and focuses its row",async()=>{
      const created={...jane,id:"contact:created@example.com",displayName:"Created Person",addresses:["created@example.com"],company:null};
      vi.mocked(mailClient.saveContactProfile).mockImplementation(async request=>({...created,...request,id:created.id}));
      vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>id===created.id?created:jane);
      vi.mocked(mailClient.listContactProfiles).mockImplementation(async()=>[created,jane]);
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Created Person"});
      fireEvent.click(screen.getByRole("button",{name:/New Contact/}));
      const dialog=screen.getByRole("dialog",{name:"New Contact"});
      fireEvent.change(within(dialog).getByLabelText("Name"),{target:{value:"Created Person"}});
      const address=within(dialog).getByRole("textbox",{name:"Email Addresses"});
      fireEvent.change(address,{target:{value:"created@example.com"}});
      fireEvent.keyDown(address,{key:"Enter"});
      fireEvent.submit(dialog.querySelector("form")!);
      await waitFor(()=>expect(screen.queryByRole("dialog",{name:"New Contact"})).not.toBeInTheDocument());
      expect(mailClient.saveContactProfile).toHaveBeenCalledWith(expect.objectContaining({displayName:"Created Person",addresses:["created@example.com"]}));
      await waitFor(()=>expect(screen.getByRole("heading",{name:"Created Person"})).toBeInTheDocument());
      const row=screen.getByRole("button",{name:/Created Person/});
      expect(row).toHaveAttribute("aria-pressed","true");
      await waitFor(()=>expect(document.activeElement).toBe(row));
      expect(screen.queryByRole("textbox",{name:"Name"})).not.toBeInTheDocument();
    });

    it("keeps the New Contact dialog open with its values when saving fails",async()=>{
      vi.mocked(mailClient.saveContactProfile).mockRejectedValueOnce(new Error("Could not save the contact"));
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      fireEvent.click(screen.getByRole("button",{name:/New Contact/}));
      const dialog=screen.getByRole("dialog",{name:"New Contact"});
      fireEvent.change(within(dialog).getByLabelText("Name"),{target:{value:"Typed Person"}});
      fireEvent.submit(dialog.querySelector("form")!);
      expect(await within(dialog).findByRole("alert")).toHaveTextContent("Could not save the contact");
      expect(within(dialog).getByLabelText("Name")).toHaveValue("Typed Person");
      fireEvent.click(within(dialog).getByRole("button",{name:"Cancel"}));
      expect(screen.queryByRole("dialog",{name:"New Contact"})).not.toBeInTheDocument();
      expect(mailClient.saveContactProfile).toHaveBeenCalledTimes(1);
    });
  });

  describe("keep in touch",()=>{
    const today=new Date();
    const localDay=(offset:number)=>new Date(today.getFullYear(),today.getMonth(),today.getDate()+offset,12).toISOString();
    const withKit=(profile:ContactProfile,intervalDays:number|null,keepInTouchDueAt:string|null,extra:Partial<ContactProfile["keepInTouch"]>={}):ContactProfile=>({...profile,keepInTouch:{...profile.keepInTouch,intervalDays,startedAt:intervalDays?localDay(-60):null,...extra},keepInTouchDueAt});

    it("applies a frequency at once without saving unsaved profile edits",async()=>{
      vi.mocked(mailClient.setKeepInTouch).mockResolvedValue([withKit(jane,30,localDay(10))]);
      const onKeepInTouchChanged=vi.fn();
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()} onKeepInTouchChanged={onKeepInTouchChanged}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      fireEvent.change(field("Company"),{target:{value:"Unsaved Co"}});
      const section=screen.getByRole("region",{name:"Keep in Touch"});
      fireEvent.click(within(section).getByRole("button",{name:"Frequency: Off"}));
      fireEvent.click(screen.getByRole("menuitemradio",{name:"Monthly"}));
      await waitFor(()=>expect(mailClient.setKeepInTouch).toHaveBeenCalledWith([jane.id],30));
      expect(await within(section).findByText(/Due .* · Last contact/)).toBeInTheDocument();
      expect(onKeepInTouchChanged).toHaveBeenCalled();
      expect(mailClient.saveContactProfile).not.toHaveBeenCalled();
      expect(field("Company")).toHaveValue("Unsaved Co");
      expect(within(section).getByText("Saved")).toBeInTheDocument();
      expect(screen.getByRole("region",{name:"Save changes"})).toHaveTextContent("Unsaved changes");
    });

    it("moves to the saved profile when a reminder is set on a mail-derived person",async()=>{
      const derived:ContactProfile={...jane,id:"derived:jane@example.com"};
      const saved=withKit(jane,7,localDay(5));
      vi.mocked(mailClient.listContactProfiles).mockResolvedValue([derived]);
      vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>id===saved.id?saved:derived);
      vi.mocked(mailClient.setKeepInTouch).mockResolvedValue([saved]);
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      fireEvent.change(field("Location"),{target:{value:"Typed but unsaved"}});
      fireEvent.click(screen.getByRole("button",{name:"Frequency: Off"}));
      fireEvent.click(screen.getByRole("menuitemradio",{name:"Weekly"}));
      await waitFor(()=>expect(mailClient.getContactProfile).toHaveBeenCalledWith(saved.id));
      expect(mailClient.setKeepInTouch).toHaveBeenCalledWith([derived.id],7);
      expect(field("Location")).toHaveValue("Typed but unsaved");
      expect(screen.getAllByRole("button",{name:/Jane Doe/})).toHaveLength(1);
    });

    it("rejects a custom interval outside 1 to 730 days before calling the backend",async()=>{
      vi.mocked(mailClient.setKeepInTouch).mockResolvedValue([withKit(jane,730,localDay(700))]);
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      fireEvent.click(screen.getByRole("button",{name:"Frequency: Off"}));
      fireEvent.click(screen.getByRole("menuitemradio",{name:"Custom…"}));
      const dialog=await screen.findByRole("dialog",{name:"Custom Frequency"});
      const days=within(dialog).getByRole("spinbutton",{name:"Every N Days"});
      for(const invalid of ["0","731"]){
        fireEvent.change(days,{target:{value:invalid}});
        fireEvent.submit(dialog.querySelector("form")!);
        expect(await within(dialog).findByRole("alert")).toHaveTextContent("Enter a whole number of days from 1 to 730");
      }
      expect(mailClient.setKeepInTouch).not.toHaveBeenCalled();
      fireEvent.change(days,{target:{value:"730"}});
      fireEvent.submit(dialog.querySelector("form")!);
      await waitFor(()=>expect(mailClient.setKeepInTouch).toHaveBeenCalledWith([jane.id],730));
      await waitFor(()=>expect(screen.queryByRole("dialog",{name:"Custom Frequency"})).not.toBeInTheDocument());
    });

    it("snoozes, ends a snooze, and logs contact outside email",async()=>{
      const due=withKit(jane,14,localDay(-2));
      const until=new Date(today.getFullYear(),today.getMonth(),today.getDate()+7).toISOString();
      const snoozed=withKit(jane,14,until,{snoozedUntil:until,snoozedAt:localDay(0)});
      vi.mocked(mailClient.getContactProfile).mockResolvedValue(due);
      vi.mocked(mailClient.snoozeKeepInTouch).mockImplementation(async(_id,value)=>value?snoozed:due);
      vi.mocked(mailClient.markContacted).mockResolvedValue(withKit(jane,14,localDay(14),{lastTouchAt:localDay(0)}));
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      const section=await screen.findByRole("region",{name:"Keep in Touch"});
      expect(await within(section).findByText(/Overdue since/)).toBeInTheDocument();

      fireEvent.click(within(section).getByText("Snooze"));
      fireEvent.click(within(section).getByRole("button",{name:"1 Week"}));
      await waitFor(()=>expect(mailClient.snoozeKeepInTouch).toHaveBeenCalledWith(jane.id,until));
      expect(await within(section).findByText(/Snoozed until/)).toBeInTheDocument();

      fireEvent.click(within(section).getByRole("button",{name:"End Snooze"}));
      await waitFor(()=>expect(mailClient.snoozeKeepInTouch).toHaveBeenLastCalledWith(jane.id,null));
      await within(section).findByText(/Overdue since/);

      fireEvent.click(within(section).getByRole("button",{name:"Mark Contacted"}));
      await waitFor(()=>expect(mailClient.markContacted).toHaveBeenCalledWith(jane.id));
      expect(await within(section).findByText(/Due .* · Last contact/)).toBeInTheDocument();
    });

    it("refuses a snooze date that is not after today",async()=>{
      vi.mocked(mailClient.getContactProfile).mockResolvedValue(withKit(jane,14,localDay(3)));
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      const section=await screen.findByRole("region",{name:"Keep in Touch"});
      await within(section).findByText(/Due /);
      fireEvent.click(within(section).getByText("Snooze"));
      fireEvent.click(within(section).getByRole("button",{name:"Until Date…"}));
      const dialog=await screen.findByRole("dialog",{name:"Snooze Until Date"});
      const pad=(value:number)=>String(value).padStart(2,"0");
      fireEvent.change(within(dialog).getByLabelText("Until Date"),{target:{value:`${today.getFullYear()}-${pad(today.getMonth()+1)}-${pad(today.getDate())}`}});
      fireEvent.submit(dialog.querySelector("form")!);
      expect(await within(dialog).findByRole("alert")).toHaveTextContent("Choose a date after today");
      expect(mailClient.snoozeKeepInTouch).not.toHaveBeenCalled();
    });

    it("lists reminders by when they fall due and upcoming birthdays, with a due count",async()=>{
      const overdue=withKit({...jane,id:"contact:o",displayName:"Olive Overdue",addresses:["o@example.com"]},7,localDay(-3));
      const dueToday=withKit({...jane,id:"contact:t",displayName:"Tara Today",addresses:["t@example.com"]},30,localDay(0));
      const later=withKit({...jane,id:"contact:l",displayName:"Liam Later",addresses:["l@example.com"]},91,localDay(40));
      const birthday:ContactProfile={...jane,id:"contact:b",displayName:"Bea Birthday",addresses:["b@example.com"],birthday:`${String(new Date(today.getFullYear(),today.getMonth(),today.getDate()+3).getMonth()+1).padStart(2,"0")}-${String(new Date(today.getFullYear(),today.getMonth(),today.getDate()+3).getDate()).padStart(2,"0")}`};
      vi.mocked(mailClient.listKeepInTouch).mockResolvedValue([overdue,dueToday,later,birthday]);
      vi.mocked(mailClient.listContactProfiles).mockResolvedValue([jane,overdue]);
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      const tab=screen.getByRole("tab",{name:/Keep in Touch/});
      expect(within(tab).getByLabelText("2 due")).toBeInTheDocument();
      // The All Contacts list flags only the contact whose reminder is due.
      expect(within(screen.getByRole("button",{name:/Olive Overdue/})).getByLabelText("Due to reconnect")).toBeInTheDocument();
      expect(within(screen.getByRole("button",{name:/Jane Doe/})).queryByLabelText("Due to reconnect")).not.toBeInTheDocument();

      fireEvent.click(tab);
      expect(tab).toHaveAttribute("aria-selected","true");
      expect(within(screen.getByRole("region",{name:"Overdue"})).getByText("Weekly · Overdue since",{exact:false})).toBeInTheDocument();
      expect(within(screen.getByRole("region",{name:"Due Today"})).getByText("Monthly · Due today")).toBeInTheDocument();
      expect(within(screen.getByRole("region",{name:"Later"})).getByText(/Quarterly · Due/)).toBeInTheDocument();
      expect(screen.queryByRole("region",{name:"This Week"})).not.toBeInTheDocument();
      expect(within(screen.getByRole("region",{name:"Upcoming Birthdays"})).getByRole("button",{name:/Bea Birthday/})).toBeInTheDocument();

      fireEvent.change(screen.getByRole("textbox",{name:"Search Contacts"}),{target:{value:"tara"}});
      expect(screen.queryByRole("region",{name:"Overdue"})).not.toBeInTheDocument();
      expect(screen.getByRole("region",{name:"Due Today"})).toBeInTheDocument();
    });

    it("lets the owner control the view and reports tab clicks",async()=>{
      const onViewChange=vi.fn();
      const {rerender}=render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()} view="all" onViewChange={onViewChange}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      fireEvent.click(screen.getByRole("button",{name:"Select"}));
      fireEvent.click(screen.getByRole("tab",{name:/Keep in Touch/}));
      expect(onViewChange).toHaveBeenCalledWith("keepInTouch");
      // Still controlled: nothing changes until the owner passes the new view.
      expect(screen.getByRole("tab",{name:"All Contacts"})).toHaveAttribute("aria-selected","true");
      rerender(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()} view="keepInTouch" onViewChange={onViewChange}/>);
      expect(screen.getByRole("tab",{name:/Keep in Touch/})).toHaveAttribute("aria-selected","true");
      rerender(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()} view="all" onViewChange={onViewChange}/>);
      // Leaving All Contacts ends a bulk selection however the view changed.
      expect(screen.getByRole("button",{name:"Select"})).toHaveAttribute("aria-pressed","false");
    });

    it("opens directly on the keep-in-touch view and explains an empty one",async()=>{
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()} initialView="keepInTouch"/>);
      expect(await screen.findByText(/No keep-in-touch reminders yet/)).toBeInTheDocument();
      expect(screen.getByRole("tab",{name:/Keep in Touch/})).toHaveAttribute("aria-selected","true");
    });

    it("sets one frequency for several selected contacts without opening them",async()=>{
      vi.mocked(mailClient.listContactProfiles).mockResolvedValue([jane,favoriteContact,newerContact]);
      vi.mocked(mailClient.setKeepInTouch).mockImplementation(async(ids,days)=>[jane,newerContact].filter(item=>ids.includes(item.id)).map(item=>withKit(item,days,localDay(20))));
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      fireEvent.click(screen.getByRole("button",{name:"Select"}));
      expect(screen.queryByRole("combobox",{name:"Keep in Touch Frequency"})).not.toBeInTheDocument();
      const bulk=screen.getByRole("button",{name:"Keep in Touch…"});
      expect(bulk).toBeDisabled();
      fireEvent.click(screen.getByRole("checkbox",{name:"Select Jane Doe"}));
      fireEvent.click(screen.getByRole("checkbox",{name:"Select Newer Person"}));
      expect(screen.getByText("2 selected")).toBeInTheDocument();
      expect(bulk).toBeEnabled();
      expect(mailClient.getContactProfile).not.toHaveBeenCalledWith(newerContact.id);
      fireEvent.click(bulk);
      expect(screen.getAllByRole("menuitem").map(item=>item.textContent)).toEqual(["Off","Weekly","Every 2 Weeks","Monthly","Every 2 Months","Quarterly","Every 6 Months","Yearly"]);
      fireEvent.click(screen.getByRole("menuitem",{name:"Monthly"}));
      await waitFor(()=>expect(mailClient.setKeepInTouch).toHaveBeenCalledWith([jane.id,newerContact.id],30));
      expect(await screen.findByText("Monthly for 2 contacts")).toHaveAttribute("role","status");
      // The open profile was in the batch, so its section shows the new reminder.
      expect(await within(screen.getByRole("region",{name:"Keep in Touch"})).findByRole("button",{name:"Frequency: Monthly"})).toBeInTheDocument();
      expect(screen.queryByRole("checkbox",{name:"Select Jane Doe"})).not.toBeInTheDocument();
      expect(mailClient.listKeepInTouch).toHaveBeenCalledTimes(2);
    });

    it("asks before discarding unsaved edits when a bulk frequency replaces the open mail-only contact",async()=>{
      const derived={...jane,id:"derived:jane@example.com"};
      const saved=withKit(jane,7,localDay(5));
      vi.mocked(mailClient.listContactProfiles).mockResolvedValue([derived]);
      vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>id===saved.id?saved:derived);
      vi.mocked(mailClient.setKeepInTouch).mockResolvedValue([saved]);
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      fireEvent.change(field("Location"),{target:{value:"Typed but unsaved"}});
      fireEvent.click(screen.getByRole("button",{name:"Select"}));
      fireEvent.click(screen.getByRole("checkbox",{name:"Select Jane Doe"}));
      fireEvent.click(screen.getByRole("button",{name:"Keep in Touch…"}));
      fireEvent.click(screen.getByRole("menuitem",{name:"Weekly"}));
      await waitFor(()=>expect(mailClient.setKeepInTouch).toHaveBeenCalledWith([derived.id],7));
      expect(await screen.findByText("Weekly for 1 contact")).toHaveAttribute("role","status");
      // The replacement would switch the open contact, so it asks first
      // instead of silently dropping the edit.
      expect(await screen.findByText("Discard unsaved changes?")).toBeInTheDocument();
      expect(field("Location")).toHaveValue("Typed but unsaved");
      expect(mailClient.getContactProfile).not.toHaveBeenCalledWith(saved.id);
      fireEvent.click(screen.getByRole("button",{name:"Keep Editing"}));
      expect(screen.queryByText("Discard unsaved changes?")).not.toBeInTheDocument();
      expect(field("Location")).toHaveValue("Typed but unsaved");
      // Discarding through the same confirm then switches to the saved contact.
      fireEvent.click(screen.getByRole("button",{name:/Jane Doe/}));
      expect(await screen.findByText("Discard unsaved changes?")).toBeInTheDocument();
      fireEvent.click(screen.getByRole("button",{name:"Discard"}));
      await waitFor(()=>expect(mailClient.getContactProfile).toHaveBeenCalledWith(saved.id));
      await waitFor(()=>expect(field("Location")).not.toHaveValue("Typed but unsaved"));
    });

    it("saves the birthday with the profile form",async()=>{
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      fireEvent.change(field("Birthday"),{target:{value:" 1990-04-02 "}});
      fireEvent.click(screen.getByRole("button",{name:/Save Contact/}));
      await waitFor(()=>expect(mailClient.saveContactProfile).toHaveBeenCalledWith(expect.objectContaining({birthday:"1990-04-02"})));
      fireEvent.change(field("Birthday"),{target:{value:""}});
      fireEvent.click(screen.getByRole("button",{name:/Save Contact/}));
      await waitFor(()=>expect(mailClient.saveContactProfile).toHaveBeenLastCalledWith(expect.objectContaining({birthday:null})));
    });
  });

  describe("contact groups",()=>{
    const board:ContactGroup={id:"group-board",name:"Board",memberIds:[],createdAt:"2026-10-01T00:00:00Z",updatedAt:"2026-10-01T00:00:00Z"};
    const withMembers=(group:ContactGroup,...memberIds:string[]):ContactGroup=>({...group,memberIds});
    const groupsView=()=>render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()} initialView="groups"/>);

    it("shows group history, opens a conversation, and refreshes after removing a member",async()=>{
      const onOpenThread=vi.fn();
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([withMembers(board,jane.id)]);
      vi.mocked(mailClient.contactGroupTimeline).mockResolvedValue([{threadId:"board-thread",accountId:"work",contactEmail:jane.addresses[0],subject:"Board plans",snippet:"Invite another person",sentAt:"2026-10-01T12:00:00Z",labels:[]}]);
      vi.mocked(mailClient.removeContactGroupMembers).mockResolvedValue(board);
      render(<ContactsWorkspace onOpenThread={onOpenThread} onSaved={vi.fn()} initialView="groups" accountId="work"/>);
      const rail=await screen.findByRole("complementary",{name:"Group context"});
      fireEvent.click(await within(rail).findByRole("button",{name:/Board plans/}));
      expect(onOpenThread).toHaveBeenCalledWith("board-thread");
      expect(mailClient.contactGroupTimeline).toHaveBeenCalledWith(board.id,0,20,"work");
      vi.mocked(mailClient.contactGroupTimeline).mockResolvedValue([]);
      fireEvent.click(await screen.findByRole("button",{name:/Remove Jane Doe/}));
      expect(await within(rail).findByText("No emails with current group members in this account.")).toBeVisible();
      expect(mailClient.contactGroupTimeline).toHaveBeenCalledTimes(2);
    });

    it("lists groups by name in the Groups view and creates one in a dialog",async()=>{
      const family:ContactGroup={...board,id:"group-family",name:"Family"};
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([withMembers(board,jane.id)]);
      vi.mocked(mailClient.createContactGroup).mockResolvedValue(family);
      groupsView();
      expect(await screen.findByRole("button",{name:/Board.*1 member/})).toHaveAttribute("aria-pressed","true");
      expect(screen.getByRole("tab",{name:"Groups"})).toHaveAttribute("aria-selected","true");
      expect(screen.getByRole("heading",{name:"Board"})).toBeInTheDocument();
      fireEvent.click(screen.getByRole("button",{name:"New Group"}));
      const dialog=screen.getByRole("dialog",{name:"New Group"});
      const name=within(dialog).getByRole("textbox",{name:"Group Name"});
      expect(within(dialog).getByRole("button",{name:"Create Group"})).toBeDisabled();
      fireEvent.change(name,{target:{value:"Family"}});
      fireEvent.submit(name);
      await waitFor(()=>expect(mailClient.createContactGroup).toHaveBeenCalledWith("Family",[],[],{color:null,icon:null}));
      expect(await screen.findByRole("button",{name:/Family.*0 members/})).toHaveAttribute("aria-pressed","true");
      expect(screen.getByRole("heading",{name:"Family"})).toBeInTheDocument();
      expect(screen.queryByRole("dialog",{name:"New Group"})).not.toBeInTheDocument();
      const list=screen.getByRole("region",{name:"Groups"});
      expect(within(list).getAllByRole("button").map(button=>button.querySelector("strong")?.textContent)).toEqual(["Board","Family"]);
    });

    it("opens the Groups view with the New Group dialog from the header, and Escape cancels it",async()=>{
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([board]);
      const onViewChange=vi.fn();
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()} onViewChange={onViewChange}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      const trigger=screen.getByRole("button",{name:"New Group"});
      act(()=>trigger.focus());
      fireEvent.click(trigger);
      expect(onViewChange).toHaveBeenCalledWith("groups");
      const dialog=screen.getByRole("dialog",{name:"New Group"});
      const name=within(dialog).getByRole("textbox",{name:"Group Name"});
      expect(name).toHaveFocus();
      fireEvent.keyDown(window,{key:"Escape"});
      expect(screen.queryByRole("dialog",{name:"New Group"})).not.toBeInTheDocument();
      expect(trigger).toHaveFocus();
      expect(screen.getByRole("tab",{name:"Groups"})).toHaveAttribute("aria-selected","true");
    });

    it("keeps the dialog open with the typed name and reports a duplicate group name",async()=>{
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([board]);
      vi.mocked(mailClient.createContactGroup).mockRejectedValue(new Error("A group named “Board” already exists"));
      groupsView();
      await screen.findByRole("button",{name:/Board/});
      fireEvent.click(screen.getByRole("button",{name:"New Group"}));
      const dialog=screen.getByRole("dialog",{name:"New Group"});
      const name=within(dialog).getByRole("textbox",{name:"Group Name"});
      fireEvent.change(name,{target:{value:"board"}});
      fireEvent.submit(name);
      expect(await screen.findByRole("alert")).toHaveTextContent("already exists");
      expect(screen.getByRole("dialog",{name:"New Group"})).toBeInTheDocument();
      expect(within(dialog).getByRole("textbox",{name:"Group Name"})).toHaveValue("board");
    });

    it("searches groups by name and explains an empty Groups view",async()=>{
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([board,{...board,id:"group-family",name:"Family"}]);
      groupsView();
      await screen.findByRole("button",{name:/Family/});
      fireEvent.change(screen.getByRole("textbox",{name:"Search Groups"}),{target:{value:"fam"}});
      expect(screen.queryByRole("button",{name:/Board/})).not.toBeInTheDocument();
      expect(screen.getByRole("button",{name:/Family/})).toBeInTheDocument();
      fireEvent.change(screen.getByRole("textbox",{name:"Search Groups"}),{target:{value:"zzz"}});
      expect(screen.getByText("No groups match this search.")).toBeInTheDocument();
      cleanup();
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([]);
      groupsView();
      expect(await screen.findByText(/No groups yet/)).toBeInTheDocument();
      expect(screen.getByText("Create a group to email several people at once")).toBeInTheDocument();
    });

    it("reads members from the whole address book, opens one, and removes one",async()=>{
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([withMembers(board,jane.id)]);
      vi.mocked(mailClient.removeContactGroupMembers).mockResolvedValue(board);
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()} initialView="groups" accountId="work@example.com"/>);
      const members=await screen.findByRole("region",{name:"Members"});
      await waitFor(()=>expect(mailClient.listContactProfiles).toHaveBeenCalledWith("",5000));
      expect(await within(members).findByRole("button",{name:/Jane Doe.*jane@example.com/})).toBeInTheDocument();
      fireEvent.click(within(members).getByRole("button",{name:"Remove Jane Doe from Board"}));
      await waitFor(()=>expect(mailClient.removeContactGroupMembers).toHaveBeenCalledWith(board.id,[jane.id]));
      expect(await within(members).findByText(/No members yet/)).toBeInTheDocument();
      expect(screen.getByText("0 members",{selector:".contact-identity-meta"})).toBeInTheDocument();
    });

    it("starts a new message to the group's members, and only when it has any",async()=>{
      vi.mocked(mailClient.listContactProfiles).mockResolvedValue([jane,newerContact]);
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([withMembers(board,jane.id,newerContact.id),{...board,id:"group-empty",name:"Empty"}]);
      const onCompose=vi.fn();
      render(<ContactsWorkspace onOpenThread={vi.fn()} onCompose={onCompose} onSaved={vi.fn()} initialView="groups"/>);
      await within(await screen.findByRole("region",{name:"Members"})).findByRole("button",{name:/Newer Person.*newer@example.com/});
      fireEvent.click(screen.getByRole("button",{name:"Email Group"}));
      expect(onCompose).toHaveBeenCalledWith("Jane Doe <jane@example.com>, Newer Person <newer@example.com>");
      fireEvent.click(screen.getByRole("button",{name:/Empty.*0 members/}));
      expect(await screen.findByRole("button",{name:"Email Group"})).toBeDisabled();
    });

    it("opens a member's profile in All Contacts",async()=>{
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([withMembers(board,jane.id)]);
      const onViewChange=vi.fn();
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()} initialView="groups" onViewChange={onViewChange}/>);
      const members=await screen.findByRole("region",{name:"Members"});
      fireEvent.click(await within(members).findByRole("button",{name:/Jane Doe.*jane@example.com/}));
      expect(onViewChange).toHaveBeenCalledWith("all");
      expect(await screen.findByRole("heading",{name:"Jane Doe"})).toBeInTheDocument();
      expect(screen.getByRole("region",{name:"Groups"})).toHaveTextContent("Board");
    });

    it("collects several contacts and typed addresses, then adds them together",async()=>{
      vi.mocked(mailClient.listContactProfiles).mockResolvedValue([jane,newerContact]);
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([board]);
      vi.mocked(mailClient.addContactGroupMembers).mockImplementation(async(_id,contactIds,emails=[])=>withMembers(board,...contactIds,...emails.map(email=>`contact:${email}`)));
      const {container}=groupsView();
      // Let the debounced first list load land, so only the add's reloads follow.
      await waitFor(()=>expect(mailClient.listContactProfiles).toHaveBeenCalledWith("",500,undefined));
      fireEvent.click(await screen.findByRole("button",{name:"Add Members"}));
      const dialogActions=()=>container.ownerDocument.querySelector(".modal-form-actions") as HTMLElement;
      expectPrimaryActionLast(dialogActions());
      expect(within(dialogActions()).getByRole("button",{name:"Add Members"})).toBeDisabled();
      const search=()=>screen.getByRole("combobox",{name:"Find Contacts to Add"});
      await waitFor(()=>expect(screen.getByRole("option",{name:"Jane Doe"})).toBeInTheDocument());
      // Choosing toggles and keeps the picker open.
      fireEvent.click(screen.getByRole("option",{name:"Jane Doe"}));
      fireEvent.click(screen.getByRole("option",{name:"Newer Person"}));
      fireEvent.click(screen.getByRole("option",{name:"Newer Person, selected"}));
      expect(screen.getByRole("option",{name:"Jane Doe, selected"})).toBeInTheDocument();
      expect(mailClient.addContactGroupMembers).not.toHaveBeenCalled();

      fireEvent.change(search(),{target:{value:"not an address"}});
      fireEvent.keyDown(search(),{key:"Enter"});
      expect(await screen.findByRole("alert")).toHaveTextContent("Type a full email address");

      // A pasted list adds every address; one already in the book selects its contact.
      fireEvent.change(search(),{target:{value:"New Person <New@Example.com>, two@example.com, newer@example.com"}});
      expect(screen.getByRole("option",{name:"Add 3 email addresses"})).toBeInTheDocument();
      fireEvent.keyDown(search(),{key:"Enter"});
      expect(search()).toHaveValue("");
      const selection=screen.getByRole("group",{name:"Selected Members"});
      expect(within(selection).getAllByText(/./,{selector:".recipient-chip-label"}).map(chip=>chip.textContent)).toEqual(["Jane Doe","Newer Person","new@example.com","two@example.com"]);
      fireEvent.click(within(selection).getByRole("button",{name:"Unselect two@example.com"}));

      const loadsBeforeAdd=vi.mocked(mailClient.listContactProfiles).mock.calls.length;
      fireEvent.click(within(dialogActions()).getByRole("button",{name:"Add 3 Members"}));
      await waitFor(()=>expect(mailClient.addContactGroupMembers).toHaveBeenCalledTimes(1));
      expect(mailClient.addContactGroupMembers).toHaveBeenCalledWith(board.id,[jane.id,newerContact.id],["new@example.com"]);
      expect(screen.queryByRole("combobox",{name:"Find Contacts to Add"})).not.toBeInTheDocument();
      // A typed address becomes a saved contact, so the address book and the list reload once each.
      await waitFor(()=>expect(vi.mocked(mailClient.listContactProfiles).mock.calls.slice(loadsBeforeAdd).map(([,limit])=>limit).sort((x,y)=>(x??0)-(y??0))).toEqual([500,5000]));
    });

    it("lists the bad entries in a pasted list and keeps the dialog open when adding fails",async()=>{
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([board]);
      vi.mocked(mailClient.addContactGroupMembers).mockRejectedValue(new Error("A group can have at most 500 members"));
      groupsView();
      fireEvent.click(await screen.findByRole("button",{name:"Add Members"}));
      const search=screen.getByRole("combobox",{name:"Find Contacts to Add"});
      fireEvent.change(search,{target:{value:"ok@example.com, nope, also bad"}});
      fireEvent.keyDown(search,{key:"Enter"});
      expect(await screen.findByRole("alert")).toHaveTextContent("These aren't full email addresses: nope, also bad");
      expect(screen.queryByRole("group",{name:"Selected Members"})).not.toBeInTheDocument();
      fireEvent.change(search,{target:{value:"ok@example.com"}});
      fireEvent.keyDown(search,{key:"Enter"});
      fireEvent.click(screen.getByRole("button",{name:"Add 1 Member"}));
      expect(await screen.findByRole("alert")).toHaveTextContent("at most 500 members");
      expect(screen.getByRole("combobox",{name:"Find Contacts to Add"})).toBeInTheDocument();
    });

    it("selects the contact a typed address belongs to instead of offering a new contact",async()=>{
      vi.mocked(mailClient.listContactProfiles).mockResolvedValue([jane,newerContact]);
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([board]);
      const {container}=groupsView();
      fireEvent.click(await screen.findByRole("button",{name:"Add Members"}));
      const search=()=>screen.getByRole("combobox",{name:"Find Contacts to Add"});
      await waitFor(()=>expect(screen.getByRole("option",{name:"Jane Doe"})).toBeInTheDocument());
      // Picking from the list clears the search, and the chip sits inside the search field.
      fireEvent.change(search(),{target:{value:"jan"}});
      fireEvent.click(screen.getByRole("option",{name:"Jane Doe"}));
      expect(search()).toHaveValue("");
      const selection=()=>screen.getByRole("group",{name:"Selected Members"});
      expect(search().parentElement).toContainElement(selection());

      // A typed address, even written with a name, starts on its owner and offers no create row.
      fireEvent.change(search(),{target:{value:"Newer <NEWER@example.com>"}});
      expect(search()).toHaveAttribute("aria-activedescendant",screen.getByRole("option",{name:"Newer Person"}).id);
      expect(screen.getByRole("option",{name:"Newer Person"})).toHaveAttribute("aria-selected","false");
      expect(screen.queryByRole("option",{name:/Add new contact/})).not.toBeInTheDocument();
      fireEvent.keyDown(search(),{key:"Enter"});
      // Typing a chosen contact's address again keeps them chosen.
      fireEvent.change(search(),{target:{value:"jane@example.com"}});
      fireEvent.keyDown(search(),{key:"Enter"});
      expect(within(selection()).getAllByText(/./,{selector:".recipient-chip-label"}).map(chip=>chip.textContent)).toEqual(["Jane Doe","Newer Person"]);
      expect(screen.getByRole("option",{name:"Jane Doe, selected"})).toBeInTheDocument();

      // Backspace in the empty field removes the last chip.
      fireEvent.keyDown(search(),{key:"Backspace"});
      expect(within(selection()).getAllByText(/./,{selector:".recipient-chip-label"}).map(chip=>chip.textContent)).toEqual(["Jane Doe"]);

      // The footer is inset with the rest of the dialog body.
      const actions=container.ownerDocument.querySelector(".modal-form-actions") as HTMLElement;
      expect(actions.closest(".modal-form")).not.toBeNull();
      expect(within(actions).getByRole("button",{name:"Add 1 Member"})).toBeEnabled();
    });

    it("says when a typed address already belongs to a member and skips it in a pasted list",async()=>{
      vi.mocked(mailClient.listContactProfiles).mockResolvedValue([jane,newerContact]);
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([withMembers(board,jane.id)]);
      let finish:(group:ContactGroup)=>void=()=>{};
      vi.mocked(mailClient.addContactGroupMembers).mockImplementation(()=>new Promise(resolve=>{finish=resolve;}));
      groupsView();
      await within(await screen.findByRole("region",{name:"Members"})).findByRole("button",{name:/Jane Doe.*jane@example.com/});
      fireEvent.click(screen.getByRole("button",{name:"Add Members"}));
      const search=()=>screen.getByRole("combobox",{name:"Find Contacts to Add"});
      fireEvent.change(search(),{target:{value:"Jane@Example.com"}});
      expect(screen.getByRole("status")).toHaveTextContent("Jane Doe is already in this group");
      expect(screen.queryByRole("option",{name:/Add new contact/})).not.toBeInTheDocument();
      fireEvent.keyDown(search(),{key:"Enter"});
      expect(screen.queryByRole("group",{name:"Selected Members"})).not.toBeInTheDocument();

      fireEvent.change(search(),{target:{value:"jane@example.com, fresh@example.com"}});
      fireEvent.keyDown(search(),{key:"Enter"});
      expect(await screen.findByRole("alert")).toHaveTextContent("Already in this group: Jane Doe");
      const selection=screen.getByRole("group",{name:"Selected Members"});
      expect(within(selection).getAllByText(/./,{selector:".recipient-chip-label"}).map(chip=>chip.textContent)).toEqual(["fresh@example.com"]);

      // The button says it's working while the add is in flight.
      fireEvent.click(screen.getByRole("button",{name:"Add 1 Member"}));
      expect(await screen.findByRole("button",{name:"Adding…"})).toBeDisabled();
      expect(mailClient.addContactGroupMembers).toHaveBeenCalledWith(board.id,[],["fresh@example.com"]);
      finish(withMembers(board,jane.id,"contact:fresh@example.com"));
      await waitFor(()=>expect(screen.queryByRole("combobox",{name:"Find Contacts to Add"})).not.toBeInTheDocument());
    });

    it("leaves current members out of the member picker",async()=>{
      vi.mocked(mailClient.listContactProfiles).mockResolvedValue([jane,newerContact]);
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([withMembers(board,jane.id)]);
      groupsView();
      await within(await screen.findByRole("region",{name:"Members"})).findByRole("button",{name:/Jane Doe.*jane@example.com/});
      fireEvent.click(screen.getByRole("button",{name:"Add Members"}));
      const options=within(screen.getByRole("listbox",{name:"Contacts"})).getAllByRole("option");
      expect(options.map(option=>option.getAttribute("aria-label"))).toEqual(["Newer Person"]);
    });

    it("saves a group edit and keeps the typed name in the dialog when it fails",async()=>{
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([board]);
      vi.mocked(mailClient.updateContactGroup).mockResolvedValueOnce({...board,name:"Directors"}).mockRejectedValueOnce(new Error("A group named “Family” already exists"));
      groupsView();
      // The workspace reloads its list on a 120 ms debounce, and that reload clears the error banner when it
      // starts. Let it finish first, or under load it can wipe the edit error this test waits to see.
      await waitFor(()=>expect(mailClient.listContactProfiles).toHaveBeenCalledWith("",500,undefined));
      await act(async()=>{});
      expect(await screen.findByRole("heading",{name:"Board"})).toBeInTheDocument();
      // The edit field flow is covered directly in ContactGroupViews.test.tsx.
      // Keep this async workspace test focused on persistence and recovery.
      fireEvent.click(screen.getByRole("button",{name:"Edit…"}));
      const dialog=screen.getByRole("dialog",{name:"Edit Group"});
      const name=within(dialog).getByRole("textbox",{name:"Group Name"});
      expect(name).toHaveValue("Board");
      fireEvent.change(name,{target:{value:"Directors"}});
      fireEvent.click(within(dialog).getByRole("radio",{name:"Teal"}));
      fireEvent.click(within(dialog).getByRole("button",{name:"Save"}));
      await waitFor(()=>expect(mailClient.updateContactGroup).toHaveBeenCalledWith(board.id,{name:"Directors",color:"teal",icon:null}));
      expect(await screen.findByRole("button",{name:/Directors/})).toBeInTheDocument();
      expect(screen.queryByRole("dialog",{name:"Edit Group"})).not.toBeInTheDocument();
      // A failed edit keeps the dialog open with the typed name and reports why.
      fireEvent.click(screen.getByRole("button",{name:"Edit…"}));
      const retry=screen.getByRole("dialog",{name:"Edit Group"});
      const retryName=within(retry).getByRole("textbox",{name:"Group Name"});
      expect(retryName).toHaveValue("Directors");
      fireEvent.change(retryName,{target:{value:"Family"}});
      fireEvent.click(within(retry).getByRole("button",{name:"Save"}));
      expect(await screen.findByRole("alert")).toHaveTextContent("already exists");
      expect(retryName).toHaveValue("Family");
      // Leaving everything unchanged saves nothing.
      fireEvent.change(retryName,{target:{value:"Directors"}});
      fireEvent.click(within(retry).getByRole("button",{name:"Save"}));
      expect(screen.queryByRole("dialog",{name:"Edit Group"})).not.toBeInTheDocument();
      expect(mailClient.updateContactGroup).toHaveBeenCalledTimes(2);
    });

    it("confirms before deleting a group",async()=>{
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([withMembers(board,jane.id)]);
      vi.mocked(mailClient.deleteContactGroup).mockResolvedValue(undefined);
      groupsView();
      fireEvent.click(await screen.findByRole("button",{name:"Delete Group"}));
      const confirm=screen.getByRole("group",{name:"Delete group"});
      expect(confirm).toHaveTextContent("Its contacts stay in your address book.");
      fireEvent.click(within(confirm).getByRole("button",{name:"Cancel"}));
      expect(mailClient.deleteContactGroup).not.toHaveBeenCalled();
      fireEvent.click(screen.getByRole("button",{name:"Delete Group"}));
      fireEvent.click(within(screen.getByRole("group",{name:"Delete group"})).getByRole("button",{name:"Delete Group"}));
      await waitFor(()=>expect(mailClient.deleteContactGroup).toHaveBeenCalledWith(board.id));
      expect(await screen.findByText("Create a group to email several people at once")).toBeInTheDocument();
      expect(mailClient.deleteContactProfile).not.toHaveBeenCalled();
    });

    it("moves between groups with arrow keys",async()=>{
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([board,{...board,id:"group-family",name:"Family"}]);
      installTestShortcuts({focusedPane:"contacts"});
      groupsView();
      await screen.findByRole("button",{name:/Board/,pressed:true});
      fireEvent.keyDown(window,{key:"ArrowDown"});
      expect(screen.getByRole("button",{name:/Family/})).toHaveAttribute("aria-pressed","true");
      expect(screen.getByRole("heading",{name:"Family"})).toBeInTheDocument();
      fireEvent.keyDown(window,{key:"ArrowUp"});
      expect(screen.getByRole("button",{name:/Board/})).toHaveAttribute("aria-pressed","true");
    });

    it("adds the open contact to a group from its profile and removes it again",async()=>{
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([board]);
      vi.mocked(mailClient.addContactGroupMembers).mockResolvedValue(withMembers(board,jane.id));
      vi.mocked(mailClient.removeContactGroupMembers).mockResolvedValue(board);
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      const section=screen.getByRole("region",{name:"Groups"});
      expect(section).toHaveTextContent("Not in any group yet.");
      fireEvent.change(field("Company"),{target:{value:"Unsaved Co"}});
      fireEvent.click(within(section).getByRole("button",{name:"Add to Group"}));
      fireEvent.click(screen.getByRole("option",{name:"Board"}));
      await waitFor(()=>expect(mailClient.addContactGroupMembers).toHaveBeenCalledWith(board.id,[jane.id]));
      expect(await within(section).findByRole("button",{name:"Board"})).toBeInTheDocument();
      // Group changes apply at once and leave the profile form alone.
      expect(mailClient.saveContactProfile).not.toHaveBeenCalled();
      expect(field("Company")).toHaveValue("Unsaved Co");
      fireEvent.click(within(section).getByRole("button",{name:"Remove from Board"}));
      await waitFor(()=>expect(mailClient.removeContactGroupMembers).toHaveBeenCalledWith(board.id,[jane.id]));
      expect(await within(section).findByText("Not in any group yet.")).toBeInTheDocument();
    });

    it("opens a group from a contact's group chip",async()=>{
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([withMembers(board,jane.id)]);
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      fireEvent.click(await within(screen.getByRole("region",{name:"Groups"})).findByRole("button",{name:"Board"}));
      expect(await screen.findByRole("heading",{name:"Board"})).toBeInTheDocument();
      expect(screen.getByRole("tab",{name:"Groups"})).toHaveAttribute("aria-selected","true");
    });

    it("moves to the saved profile when a mail-derived person joins a group",async()=>{
      const derived:ContactProfile={...jane,id:"derived:jane@example.com"};
      vi.mocked(mailClient.listContactProfiles).mockResolvedValue([derived]);
      vi.mocked(mailClient.getContactProfile).mockImplementation(async id=>id===jane.id?jane:derived);
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([board]);
      vi.mocked(mailClient.addContactGroupMembers).mockResolvedValue(withMembers(board,jane.id));
      vi.mocked(mailClient.resolveContactIds).mockResolvedValue({"jane@example.com":jane.id});
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      fireEvent.click(within(screen.getByRole("region",{name:"Groups"})).getByRole("button",{name:"Add to Group"}));
      fireEvent.click(screen.getByRole("option",{name:"Board"}));
      await waitFor(()=>expect(mailClient.addContactGroupMembers).toHaveBeenCalledWith(board.id,[derived.id]));
      await waitFor(()=>expect(mailClient.getContactProfile).toHaveBeenCalledWith(jane.id));
      expect(await within(screen.getByRole("region",{name:"Groups"})).findByRole("button",{name:"Board"})).toBeInTheDocument();
    });

    it("creates a group for the selected contacts from the bulk bar",async()=>{
      const clients:ContactGroup={...board,id:"group-clients",name:"Clients",memberIds:[jane.id,favoriteContact.id]};
      vi.mocked(mailClient.listContactProfiles).mockResolvedValue([jane,favoriteContact]);
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([board]);
      vi.mocked(mailClient.createContactGroup).mockResolvedValue(clients);
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      fireEvent.click(screen.getByRole("button",{name:"Select"}));
      const addButton=screen.getByRole("button",{name:"Add to Group…"});
      expect(addButton).toBeDisabled();
      fireEvent.click(screen.getByRole("checkbox",{name:"Select Jane Doe"}));
      fireEvent.click(screen.getByRole("checkbox",{name:"Select Favorite Person"}));
      fireEvent.click(addButton);
      expect(screen.getByText("Add 2 contacts to a group")).toBeInTheDocument();
      fireEvent.change(screen.getByRole("combobox",{name:"Find or create a group"}),{target:{value:"Clients"}});
      fireEvent.click(screen.getByRole("option",{name:/Create group “Clients”/}));
      await waitFor(()=>expect(mailClient.createContactGroup).toHaveBeenCalledWith("Clients",[jane.id,favoriteContact.id]));
      expect(await screen.findByRole("status")).toHaveTextContent("Added 2 contacts to Clients");
      expect(screen.queryByRole("checkbox",{name:"Select Jane Doe"})).not.toBeInTheDocument();
    });

    it("keeps the group picker open with the error when adding fails",async()=>{
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([board]);
      vi.mocked(mailClient.addContactGroupMembers).mockRejectedValue(new Error("A group can have at most 500 members"));
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      fireEvent.click(within(screen.getByRole("region",{name:"Groups"})).getByRole("button",{name:"Add to Group"}));
      fireEvent.click(screen.getByRole("option",{name:"Board"}));
      expect(await screen.findByRole("alert")).toHaveTextContent("at most 500 members");
      expect(screen.getByRole("combobox",{name:"Find or create a group"})).toBeInTheDocument();
    });

    it("refreshes group members after deleting a contact",async()=>{
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([withMembers(board,jane.id)]);
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      expect(mailClient.listContactGroups).toHaveBeenCalledTimes(1);
      fireEvent.click(screen.getByRole("button",{name:"Delete Contact"}));
      fireEvent.click(screen.getByRole("button",{name:"Confirm"}));
      await waitFor(()=>expect(mailClient.listContactGroups).toHaveBeenCalledTimes(2));
    });
  });
});
