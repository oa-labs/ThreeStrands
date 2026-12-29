import { installTestShortcuts } from "./test/commandContext";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ContactGroup } from "./domain";
import { ContactsWorkspace, resetStashedEditForTests } from "./ContactsWorkspace";
import { runWorkspaceCommand } from "./workspaceCommands";
import { mailClient } from "./data/client";
import { clearAiApiKey, setAiApiKey } from "./aiSettings";
import { jane, newerContact, resetContactsMailClientMocks } from "./test/contactsWorkspaceHarness";

vi.mock("./data/client",()=>({mailClient:{rankContactGroupCandidates:vi.fn().mockResolvedValue([]),searchEventLocations:vi.fn().mockResolvedValue([]),listContactProfiles:vi.fn(),getContactProfile:vi.fn(),saveContactProfile:vi.fn(),deleteContactProfile:vi.fn(),contactTimeline:vi.fn(),contactGroupTimeline:vi.fn(),enrichContact:vi.fn(),listKeepInTouch:vi.fn(),setKeepInTouch:vi.fn(),snoozeKeepInTouch:vi.fn(),markContacted:vi.fn(),contactFiles:vi.fn(),fileStars:vi.fn().mockResolvedValue([]),setFileStar:vi.fn().mockResolvedValue(undefined),openAttachment:vi.fn(),resolveContactIds:vi.fn(),listContactGroups:vi.fn(),createContactGroup:vi.fn(),updateContactGroup:vi.fn(),addContactGroupMembers:vi.fn(),removeContactGroupMembers:vi.fn(),deleteContactGroup:vi.fn(),mergeContacts:vi.fn(),listContactTasks:vi.fn().mockResolvedValue([]),listOpenPromises:vi.fn().mockResolvedValue([]),noteBacklinks:vi.fn()}}));

describe("ContactsWorkspace",()=>{
  beforeEach(()=>{
    localStorage.clear();
    resetContactsMailClientMocks();
  });
  // Enhance With AI needs a key as well as the switch; tests that turn the switch on get one.
  beforeEach(async()=>{await setAiApiKey("test-key");});
  afterEach(async()=>{cleanup();resetStashedEditForTests();vi.clearAllMocks();localStorage.clear();await clearAiApiKey();});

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
});
