import { installTestShortcuts } from "./test/commandContext";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ContactGroup, ContactProfile } from "./domain";
import { ContactsWorkspace, resetStashedEditForTests } from "./ContactsWorkspace";
import { mailClient } from "./data/client";
import { clearAiApiKey, setAiApiKey } from "./aiSettings";
import { expectPrimaryActionLast } from "./test/sharedButtons";
import { favoriteContact, field, jane, newerContact, resetContactsMailClientMocks } from "./test/contactsWorkspaceHarness";

vi.mock("./data/client",()=>({mailClient:{rankContactGroupCandidates:vi.fn().mockResolvedValue([]),searchEventLocations:vi.fn().mockResolvedValue([]),listContactProfiles:vi.fn(),getContactProfile:vi.fn(),saveContactProfile:vi.fn(),deleteContactProfile:vi.fn(),contactTimeline:vi.fn(),contactGroupTimeline:vi.fn(),enrichContact:vi.fn(),listKeepInTouch:vi.fn(),setKeepInTouch:vi.fn(),snoozeKeepInTouch:vi.fn(),markContacted:vi.fn(),contactFiles:vi.fn(),fileStars:vi.fn().mockResolvedValue([]),setFileStar:vi.fn().mockResolvedValue(undefined),openAttachment:vi.fn(),resolveContactIds:vi.fn(),listContactGroups:vi.fn(),createContactGroup:vi.fn(),updateContactGroup:vi.fn(),addContactGroupMembers:vi.fn(),removeContactGroupMembers:vi.fn(),deleteContactGroup:vi.fn(),mergeContacts:vi.fn(),listContactTasks:vi.fn().mockResolvedValue([]),listOpenPromises:vi.fn().mockResolvedValue([]),noteBacklinks:vi.fn()}}));

describe("ContactsWorkspace",()=>{
  beforeEach(()=>{
    localStorage.clear();
    resetContactsMailClientMocks();
  });
  // Enhance With AI needs a key as well as the switch; tests that turn the switch on get one.
  beforeEach(async()=>{await setAiApiKey("test-key");});
  afterEach(async()=>{cleanup();resetStashedEditForTests();vi.clearAllMocks();localStorage.clear();await clearAiApiKey();});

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
      const janeEmail=jane.addresses[0];
      if (!janeEmail) throw new Error("expected Jane Doe address");
      vi.mocked(mailClient.listContactGroups).mockResolvedValue([withMembers(board,jane.id)]);
      vi.mocked(mailClient.contactGroupTimeline).mockResolvedValue([{threadId:"board-thread",accountId:"work",contactEmail:janeEmail,subject:"Board plans",snippet:"Invite another person",sentAt:"2026-10-01T12:00:00Z",labels:[]}]);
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
