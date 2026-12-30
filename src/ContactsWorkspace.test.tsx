import { installTestShortcuts } from "./test/commandContext";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ContactProfile } from "./domain";
import { ContactsWorkspace, resetStashedEditForTests } from "./ContactsWorkspace";
import { runWorkspaceCommand, workspaceCommandAvailable } from "./workspaceCommands";
import { mailClient } from "./data/client";
import { clearAiApiKey, setAiApiKey } from "./aiSettings";
import { expectPrimaryActionLast, expectSharedButtons } from "./test/sharedButtons";
import { field, jane, newerContact, resetContactsMailClientMocks } from "./test/contactsWorkspaceHarness";
import { installTauriInternals } from "./test/tauriInternals";

const listenMock = vi.hoisted(() => vi.fn(async (_event: string, _handler: (event: { payload: unknown }) => void) => () => {}));
vi.mock("@tauri-apps/api/event", () => ({ listen: listenMock }));

vi.mock("./data/client",()=>({mailClient:{rankContactGroupCandidates:vi.fn().mockResolvedValue([]),searchEventLocations:vi.fn().mockResolvedValue([]),listContactProfiles:vi.fn(),getContactProfile:vi.fn(),saveContactProfile:vi.fn(),deleteContactProfile:vi.fn(),contactTimeline:vi.fn(),contactGroupTimeline:vi.fn(),enrichContact:vi.fn(),listKeepInTouch:vi.fn(),setKeepInTouch:vi.fn(),snoozeKeepInTouch:vi.fn(),markContacted:vi.fn(),contactFiles:vi.fn(),fileStars:vi.fn().mockResolvedValue([]),setFileStar:vi.fn().mockResolvedValue(undefined),openAttachment:vi.fn(),resolveContactIds:vi.fn(),listContactGroups:vi.fn(),createContactGroup:vi.fn(),updateContactGroup:vi.fn(),addContactGroupMembers:vi.fn(),removeContactGroupMembers:vi.fn(),deleteContactGroup:vi.fn(),mergeContacts:vi.fn(),listContactTasks:vi.fn().mockResolvedValue([]),listOpenPromises:vi.fn().mockResolvedValue([]),noteBacklinks:vi.fn()}}));

describe("ContactsWorkspace",()=>{
  beforeEach(()=>{
    localStorage.clear();
    resetContactsMailClientMocks();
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

  it("reports a rejected system-contacts listener while the window event still refreshes", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const reason = new Error("listen failed");
    listenMock.mockImplementation(async (event: string) =>
      event === "system-contacts-changed" ? Promise.reject(reason) : () => {});
    installTauriInternals({ invoke: vi.fn().mockResolvedValue(undefined) });
    try {
      render(<ContactsWorkspace onOpenThread={vi.fn()} onSaved={vi.fn()}/>);
      await screen.findByRole("heading",{name:"Jane Doe"});
      await waitFor(() => expect(warn).toHaveBeenCalledWith("system-contacts-changed listener failed:", reason));
      const calls = vi.mocked(mailClient.listContactProfiles).mock.calls.length;
      fireEvent(window, new Event("threestrands:system-contacts-changed"));
      await waitFor(() => expect(vi.mocked(mailClient.listContactProfiles).mock.calls.length).toBeGreaterThan(calls));
      expect(() => cleanup()).not.toThrow();
    } finally {
      Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
      warn.mockRestore();
      listenMock.mockImplementation(async () => () => {});
    }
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
});
