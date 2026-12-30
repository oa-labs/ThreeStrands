import { ContactCommitments, useContactCommitments } from "./ContactCommitments";
import { useWorkspaceBackdrop } from "./TodayBackdrop";
import { AccountScopeChip } from "./AccountScope";
import { AiCancelButton } from "./AiRequestControls";
import { listenNativeEvent } from "./nativeEvents";
import { useAiAvailability } from "./useAiAvailability";
import { useWorkspaceCommands } from "./workspaceCommands";
import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode, type TextareaHTMLAttributes } from "react";
import { CircleAlert, Check, ContactRound, Heart, LoaderCircle, Pencil, Plus, Search, Sparkles, Trash, UserRound, Users } from "lucide-react";
import { Modal } from "./AppChrome";
import { ContactManagement, MergeContactsDialog } from "./ContactManagement";
import { ContactAddressField, ContactLinksField, ContactReadAddresses } from "./ContactAddressField";
import { mailClient } from "./data/client";
import type { ContactFieldSuggestion, ContactGroup, ContactGroupStyle, ContactProfile, ContactTimelineItem, SaveContactRequest } from "./domain";
import { readAiRequestConfig } from "./aiSettings";
import { errorMessage } from "./errors";
import { MoreActionsMenu } from "./MoreActionsMenu";
import { PanelResizeHandle, useContactListWidth } from "./PanelResizeHandle";
import { SidePanelControls, useSidePanel } from "./SidePanel";

/** The id of the side panel beside a contact or a group: one is shown at a time. */
const CONTACTS_SIDE_PANEL_ID = "contacts-side-panel";
const contactsSidePanel = () => document.getElementById(CONTACTS_SIDE_PANEL_ID);
import { KeepInTouchSection } from "./KeepInTouchSection";
import { useContactsSelection } from "./useContactsSelection";
import { GroupRecentEmails } from "./GroupRecentEmails";
import { ContactGroupDetail, ContactGroupList, ContactGroupPicker, ContactGroupsSection } from "./ContactGroupViews";
import { filterGroups, groupsForContact } from "./contactGroups";
import { ContactFilesSection, ContextSectionHeader, RecentEmailsSection } from "./ContextSections";
import { KEEP_IN_TOUCH_FREQUENCIES, KEEP_IN_TOUCH_GROUPS, UPCOMING_BIRTHDAY_DAYS, describeBirthday, describeDue, formatKeepInTouchDate, frequencyLabel, isKeepInTouchDue, keepInTouchStatus, lastTouchAt, nextBirthday } from "./keepInTouch";

import { adjacentContactsView, type ContactsView } from "./contactsView";
import { ICON_SIZE } from "./iconSizes";
import { NoteBacklinkSection, useNoteBacklinks } from "./NoteEntityContext";
import { contactNoteReferences } from "./noteEntities";
import { LocationField } from "./LocationField";
import { SEARCH_INPUT_ATTRIBUTES } from "./searchInputAttributes";
import { submitOnModEnter } from "./submitOnModEnter";
import { formatShortcut } from "./shortcutLabels";

export type { ContactsView };
const byGroupName = (a:ContactGroup,b:ContactGroup) => a.name.localeCompare(b.name,undefined,{sensitivity:"base"})||a.id.localeCompare(b.id);
const stripPhonePunctuation = (value:string) => value.replace(/[\s\-().+]/g,"").toLocaleLowerCase();
const matchesQuery = (profile:ContactProfile,needle:string) => !needle || `${profile.displayName??""} ${profile.addresses.join(" ")} ${profile.company??""} ${profile.phone??""}`.toLocaleLowerCase().includes(needle) || (!!profile.phone && /^[\d\s\-().+]+$/.test(needle) && /\d/.test(needle) && stripPhonePunctuation(profile.phone).includes(stripPhonePunctuation(needle)));

const empty = (): SaveContactRequest => ({ id:null,displayName:"",role:"",company:"",phone:"",location:null,bio:"",notes:"",links:[],photoData:null,favorite:false,addresses:[],birthday:"" });
const draftFrom = (item:ContactProfile): SaveContactRequest => ({ id:item.id,displayName:item.displayName??"",role:item.role??"",company:item.company??"",phone:item.phone??"",location:item.location,bio:item.bio??"",notes:item.notes??"",links:item.links,photoData:item.photoData,favorite:item.favorite,addresses:item.addresses,birthday:item.birthday??"" });
// Everything Save contact writes. Favorite saves on its own, so it never
// leaves the form with unsaved changes.
const formSnapshot = (value:SaveContactRequest) => JSON.stringify([value.displayName??"",value.role??"",value.company??"",value.phone??"",value.location??"",value.bio??"",value.notes??"",value.links,value.photoData??null,value.addresses,value.birthday??""]);
// Optional fields stay collapsed to an "Add" button until they hold a value
// or the user asks for them, so empty inputs don't crowd out real details.
type OptionalField = "phone"|"company"|"location"|"birthday"|"links"|"bio"|"notes";
type FocusField = "displayName"|"role"|"addresses"|OptionalField;
// A dirty edit kept in memory when the workspace unmounts (leaving Contacts,
// opening an email from the rail, an account switch), so returning restores
// it. Module scope only, never persisted: quitting the app loses it.
type StashedEdit={contactId:string;draft:SaveContactRequest;revealedFields:OptionalField[];activeField:FocusField};
let stashedEdit:StashedEdit|null=null;
/** The stash deliberately survives unmount; tests reset it between cases. */
export function resetStashedEditForTests(){stashedEdit=null;}
type PendingSwitch={kind:"select"|"enter"|"open"|"openGroup";id:string}|{kind:"view";view:ContactsView};
const OPTIONAL_FIELDS:{field:OptionalField;label:string}[] = [{field:"phone",label:"Phone"},{field:"company",label:"Company"},{field:"location",label:"Location"},{field:"birthday",label:"Birthday"},{field:"links",label:"Links"},{field:"bio",label:"About"},{field:"notes",label:"Notes"}];
const optionalFieldHasValue = (value:Pick<SaveContactRequest,OptionalField>,field:OptionalField) => field==="links"?value.links.length>0:!!(value[field]??"").trim();
const CONTACT_SUGGESTION_FIELD_LABELS:Record<ContactFieldSuggestion["field"],string> = { displayName:"Name",role:"Role",company:"Company",phone:"Phone",location:"Location",bio:"About",link:"Link" };
// The excerpt is the exact source text that justifies the suggestion. For a
// value copied verbatim from the email (a link, most often) it's identical to
// the suggested value, so showing it again underneath is pure noise.
const suggestionHasDistinctEvidence = (item:ContactFieldSuggestion) => item.excerpt.trim().toLowerCase() !== item.value.trim().toLowerCase();
// "Enhance with AI" only fills fields that hold nothing, judged from the form
// as the user sees it: a field typed into but not saved counts as filled, and
// Links counts as filled as soon as it holds any link, so suggestions never
// overwrite or extend what is already there.
const CONTACT_ENRICH_FIELDS:ContactFieldSuggestion["field"][]=["displayName","role","company","phone","location","bio","link"];
const enrichFieldIsEmpty=(draft:SaveContactRequest,field:ContactFieldSuggestion["field"])=>field==="link"?draft.links.length===0:!(draft[field]??"").trim();
// The rail is the contact page's only home for history, so it shows more rows
// than the email sidebar before "Show more".
const CONTACT_RECENT_EMAIL_ROWS = 8;
const photoUrl = (value:string|null) => value ? `data:image/jpeg;base64,${value}` : null;
async function encodePhoto(file:File):Promise<string>{
  const bitmap=await createImageBitmap(file); const scale=Math.min(1,160/Math.max(bitmap.width,bitmap.height));
  const canvas=document.createElement("canvas"); canvas.width=Math.max(1,Math.round(bitmap.width*scale));canvas.height=Math.max(1,Math.round(bitmap.height*scale));
  const context=canvas.getContext("2d"); if(!context)throw new Error("Could not read the selected photo"); context.drawImage(bitmap,0,0,canvas.width,canvas.height);bitmap.close();
  let quality=.82;let data=canvas.toDataURL("image/jpeg",quality).split(",")[1]??"";
  while(data.length>87_000&&quality>.35){quality-=.1;data=canvas.toDataURL("image/jpeg",quality).split(",")[1]??"";}
  if(data.length>87_000)throw new Error("Photo is too large to save after resizing"); return data;
}

export function ContactsWorkspace({onOpenThread,onOpenNote,onOpenTask,commitmentsRefreshKey,onCompose,onSaved,onOpenAiSettings,initialContactId=null,accountId=null,initialView="all",view:controlledView,onViewChange,onKeepInTouchChanged}:{onOpenThread(id:string):void;onOpenTask?(id:string):void;commitmentsRefreshKey?:string;/** Opens a note from the contact's Notes section. */onOpenNote?(id:string,markerId?:string,referenceHref?:string):void;onCompose?(to:string):void;onOpenAiSettings?():void;onSaved():void;initialContactId?:string|null;accountId?:string|null;initialView?:ContactsView;view?:ContactsView;onViewChange?(view:ContactsView):void;onKeepInTouchChanged?():void}){
  const expectedViewRef=useRef<ContactsView|null>(null);
  // The view is controlled when the app owns it (so Tab can switch it and it
  // is remembered); standalone renders fall back to local state.
  const [localView,setLocalView]=useState<ContactsView>(initialView);const view=controlledView??localView;const changeView=(next:ContactsView)=>{expectedViewRef.current=next;setLocalView(next);onViewChange?.(next);};const [kitProfiles,setKitProfiles]=useState<ContactProfile[]>([]);const [selecting,setSelecting]=useState(false);const [checkedIds,setCheckedIds]=useState<string[]>([]);const [bulkNotice,setBulkNotice]=useState<string|null>(null);
  const [kitLoaded,setKitLoaded]=useState(false);
  const [merging,setMerging]=useState(false);const [profileRevision,setProfileRevision]=useState(0);
  const [query,setQuery]=useState("");const [profiles,setProfiles]=useState<ContactProfile[]>([]);const [allSelectedId,setAllSelectedId]=useContactsSelection("all",accountId);const [kitSelectedId,setKitSelectedId]=useContactsSelection("keepInTouch",accountId);const selectedId=view==="keepInTouch"?kitSelectedId:allSelectedId;const setSelectedId=view==="keepInTouch"?setKitSelectedId:setAllSelectedId;const [profile,setProfile]=useState<ContactProfile|null>(null);
  const addressKey=profile?.addresses.join("\n")??"";
  const noteReferences=useMemo(()=>contactNoteReferences(addressKey?addressKey.split("\n"):[]),[addressKey]);
  const noteMentions=useNoteBacklinks(onOpenNote?noteReferences:[]);
  const [timeline,setTimeline]=useState<ContactTimelineItem[]>([]);const [timelineHasMore,setTimelineHasMore]=useState(false);const [draft,setDraft]=useState<SaveContactRequest>(empty());const [loading,setLoading]=useState(true);const [busy,setBusy]=useState(false);const [error,setError]=useState<string|null>(null);const [confirmDelete,setConfirmDelete]=useState(false);const [suggestions,setSuggestions]=useState<ContactFieldSuggestion[]>([]);const [enrichNotice,setEnrichNotice]=useState<{text:string;failed:boolean}|null>(null);const [enriching,setEnriching]=useState(false);const [moreEmailsAvailable,setMoreEmailsAvailable]=useState(false);const [emailsReviewed,setEmailsReviewed]=useState(0);const [revealedFields,setRevealedFields]=useState<OptionalField[]>([]);
  const [groups,setGroups]=useState<ContactGroup[]>([]);const [selectedGroupId,setSelectedGroupId]=useContactsSelection("groups",accountId);const [bookProfiles,setBookProfiles]=useState<ContactProfile[]>([]);const [groupPicker,setGroupPicker]=useState<{contactIds:string[];source:"profile"|"bulk"}|null>(null);const [creatingGroup,setCreatingGroup]=useState(false);
  // The profile is read text until edit mode is entered on purpose; the mode
  // is scoped to the contact it was entered for, so selecting another contact
  // (or saving under a new id) is tracked by id, not by a bare boolean.
  const [editingForId,setEditingForId]=useState<string|null>(null);
  const [creating,setCreating]=useState(false);
  const [confirmingDiscard,setConfirmingDiscard]=useState(false);
  const [pendingSwitch,setPendingSwitch]=useState<PendingSwitch|null>(null);
  const [saveError,setSaveError]=useState<string|null>(null);
  const [focusRequest,setFocusRequest]=useState<{field:FocusField;nonce:number}|null>(null);
  const searchRef=useRef<HTMLInputElement>(null);
  const editorRef=useRef<HTMLDivElement>(null);
  const selectedItemRef=useRef<HTMLButtonElement|null>(null);
  const editButtonRef=useRef<HTMLButtonElement|null>(null);
  const keepEditingRef=useRef<HTMLButtonElement|null>(null);
  const editOriginRef=useRef<"list"|"button">("button");
  const activeFieldRef=useRef<FocusField>("displayName");
  const focusNonceRef=useRef(0);
  const draftRef=useRef<SaveContactRequest>(draft);
  const focusSelectedRowRef=useRef(false);
  const requestedContactId=useRef(initialContactId);
  const preserveSuggestionsForId=useRef<string|null>(null);
  const preserveDraftForId=useRef<string|null>(null);
  const mountRestorePendingRef=useRef(!initialContactId&&stashedEdit!==null);
  // A stash restores only once the selection has settled (first load done, or
  // the user picks a contact): the persisted selection can briefly name the
  // stashed contact on mount before an explicit open request replaces it.
  const stashRestoreReadyRef=useRef(false);
  const prevViewRef=useRef(view);
  const dirtyEditingRef=useRef(false);
  const editSnapshotRef=useRef<{editingForId:string|null;selectedId:string|null;profile:ContactProfile|null;draft:SaveContactRequest;revealedFields:OptionalField[]}>({editingForId:null,selectedId:null,profile:null,draft:empty(),revealedFields:[]});
  const stashCurrentEdit=useCallback(()=>{const snap=editSnapshotRef.current;if(!snap.editingForId||!snap.profile)return;if(formSnapshot(snap.draft)===formSnapshot(draftFrom(snap.profile)))return;stashedEdit={contactId:snap.editingForId,draft:{...snap.draft},revealedFields:[...snap.revealedFields],activeField:activeFieldRef.current};},[]);
  // Profile Suggestions show only with a provider chosen and Contact Enrichment on; without a key they explain the setup left.
  const { aiContactFeatureEnabled: aiEnabled, aiContactAvailable: aiReady } = useAiAvailability(false);
  useEffect(()=>{draftRef.current=draft;},[draft]);
  // A reload never moves the selection away from a contact being edited with
  // unsaved changes, even when the reload filters that contact out. On mount
  // with a stashed edit and no explicit open request, the stash wins.
  const load=useCallback(async(keepProfile?:ContactProfile)=>{setLoading(true);setError(null);try{let result=await mailClient.listContactProfiles(query,500,accountId??undefined);const requestedId=requestedContactId.current;if(requestedId&&!query.trim()){requestedContactId.current=null;mountRestorePendingRef.current=false;if(!result.some(item=>item.id===requestedId)){const requestedProfile=await mailClient.getContactProfile(requestedId);if(requestedProfile)result=[requestedProfile,...result];}}if(keepProfile&&!result.some(item=>item.id===keepProfile.id)&&!query.trim())result=[keepProfile,...result];setProfiles(result);if(view==="all"){if(keepProfile)mountRestorePendingRef.current=false;const stash=stashedEdit;if(!keepProfile&&!requestedId&&!query.trim()&&mountRestorePendingRef.current&&stash){mountRestorePendingRef.current=false;setAllSelectedId(stash.contactId);setProfileRevision(value=>value+1);}else setAllSelectedId(current=>keepProfile?.id??(requestedId&&result.some(item=>item.id===requestedId)?requestedId:dirtyEditingRef.current&&current?current:current&&result.some(item=>item.id===current)?current:result[0]?.id??null));}stashRestoreReadyRef.current=true;}catch(reason){setError(errorMessage(reason));}finally{setLoading(false);}},[query,accountId,setAllSelectedId,setProfileRevision,view]);
  useEffect(()=>{const timer=setTimeout(()=>void load(),120);return()=>clearTimeout(timer);},[load]);
  // Reminders and birthdays are shared across accounts, like saved profiles.
  const loadKeepInTouch=useCallback(async()=>{try{setKitProfiles(await mailClient.listKeepInTouch());setKitLoaded(true);}catch(reason){setError(errorMessage(reason));}},[]);
  useEffect(()=>{void loadKeepInTouch();},[loadKeepInTouch]);
  // Groups are shared across accounts, like saved profiles.
  const loadGroups=useCallback(async()=>{try{const result=await mailClient.listContactGroups();setGroups(result);setSelectedGroupId(current=>current&&result.some(item=>item.id===current)?current:result[0]?.id??null);}catch(reason){setError(errorMessage(reason));}},[setSelectedGroupId]);
  useEffect(()=>{void loadGroups();},[loadGroups]);
  // A group's members can come from any account, so the Groups view reads the whole address book.
  const loadBookProfiles=useCallback(async()=>{try{setBookProfiles(await mailClient.listContactProfiles("",5000));}catch(reason){setError(errorMessage(reason));}},[]);
  useEffect(()=>{if(view==="groups")void loadBookProfiles();},[view,loadBookProfiles]);
  const groupChanged=(next:ContactGroup)=>setGroups(current=>[...current.filter(item=>item.id!==next.id),next].sort(byGroupName));
  const runGroupAction=async<T,>(work:()=>Promise<T>):Promise<T|null>=>{setBusy(true);setError(null);try{return await work();}catch(reason){setError(errorMessage(reason));return null;}finally{setBusy(false);}};
  const createGroup=async(name:string,style:ContactGroupStyle)=>{const created=await runGroupAction(()=>mailClient.createContactGroup(name,[],[],style));if(!created)return false;groupChanged(created);setSelectedGroupId(created.id);return true;};
  const updateGroup=async(id:string,changes:{name:string;color:string|null;icon:string|null})=>{const updated=await runGroupAction(()=>mailClient.updateContactGroup(id,changes));if(updated)groupChanged(updated);return !!updated;};
  const deleteGroup=async(id:string)=>{const deleted=await runGroupAction(async()=>{await mailClient.deleteContactGroup(id);return true;});if(!deleted)return;setGroups(current=>{const rest=current.filter(item=>item.id!==id);setSelectedGroupId(rest[0]?.id??null);return rest;});};
  const removeFromGroup=async(id:string,contactId:string)=>{const next=await runGroupAction(()=>mailClient.removeContactGroupMembers(id,[contactId]));if(next)groupChanged(next);};
  // Adding a mail-derived contact or a typed address saves a contact, so the lists refresh.
  const addToGroup=async(id:string,contactIds:string[],emails:string[])=>{const next=await mailClient.addContactGroupMembers(id,contactIds,emails);groupChanged(next);if(emails.length||contactIds.some(item=>item.startsWith("derived:"))){void loadBookProfiles();void load();}};
  const pickGroup=async(groupId:string|null,name="")=>{
    if(!groupPicker)return;const ids=groupPicker.contactIds;
    const next=groupId?await mailClient.addContactGroupMembers(groupId,ids):await mailClient.createContactGroup(name,ids);groupChanged(next);
    if(groupPicker.source==="bulk"){setBulkNotice(`Added ${ids.length} ${ids.length===1?"contact":"contacts"} to ${next.name}`);stopSelecting();}
    if(!ids.some(item=>item.startsWith("derived:")))return;
    void load();
    // The open profile was mail-derived: show it under its new saved id.
    if(profile?.id.startsWith("derived:")&&ids.includes(profile.id)){const owners=await mailClient.resolveContactIds(profile.addresses);const primaryAddress=profile.addresses[0];const savedId=primaryAddress===undefined?undefined:owners[primaryAddress];const saved=savedId?await mailClient.getContactProfile(savedId):null;if(saved)onSectionChanged(saved);}
  };
  const keepInTouchChanged=(updated:ContactProfile[],previousId?:string|null)=>{
    setProfiles(current=>{const ids=new Set([...updated.map(item=>item.id),...(previousId?[previousId]:[])]);const kept=current.filter(item=>!ids.has(item.id)&&!updated.some(next=>next.addresses.some(address=>item.addresses.includes(address))));return [...kept,...updated.map(next=>{const prior=current.find(item=>item.id===next.id||item.id===previousId);return prior?{...next,sentCount:prior.sentCount,receivedCount:prior.receivedCount,lastInteractedAt:prior.lastInteractedAt}:next;})];});
    void loadKeepInTouch();onKeepInTouchChanged?.();
  };
  const onSectionChanged=(updated:ContactProfile)=>{
    const previousId=profile?.id??null;setProfile(updated);keepInTouchChanged([updated],previousId);
    // Setting a reminder on a mail-derived contact saves it under a new id.
    if(updated.id!==selectedId){setDraft(current=>({...current,id:updated.id}));preserveDraftForId.current=updated.id;preserveSuggestionsForId.current=updated.id;setSelectedId(updated.id);}
  };
  const toggleChecked=(id:string)=>setCheckedIds(current=>current.includes(id)?current.filter(value=>value!==id):[...current,id]);
  const stopSelecting=()=>{setSelecting(false);setCheckedIds([]);};
  // Bulk selection exists only in All Contacts.
  useEffect(()=>{if(view!=="all"){setSelecting(false);setCheckedIds([]);}},[view]);
  const applyBulkFrequency=async(value:string)=>{if(!value||!checkedIds.length)return;const days=value==="off"?null:Number(value);setBusy(true);setError(null);setBulkNotice(null);try{const updated=await mailClient.setKeepInTouch(checkedIds,days);keepInTouchChanged(updated);setBulkNotice(days===null?`Keep in touch turned off for ${updated.length} ${updated.length===1?"contact":"contacts"}`:`${frequencyLabel(days)} for ${updated.length} ${updated.length===1?"contact":"contacts"}`);stopSelecting();if(selectedId&&!updated.some(item=>item.id===selectedId)){const replaced=updated.find(item=>profile?.addresses.some(address=>item.addresses.includes(address)));if(replaced){if(editing&&unsaved&&replaced.id!==selectedId)confirmDiscardSwitch({kind:"select",id:replaced.id});else setSelectedId(replaced.id);}}else if(selectedId){const current=updated.find(item=>item.id===selectedId);if(current)setProfile(current);}}catch(reason){setError(errorMessage(reason));}finally{setBusy(false);}};
  // Leaving the workspace unmounts this component: keep a dirty edit (and
  // only a dirty one) for the next mount. Runs in the unmount path itself, so
  // every way of leaving is covered.
  useEffect(()=>()=>{stashCurrentEdit();},[stashCurrentEdit]);
  // A view change that did not come through this component (the app's Tab
  // cycling sets the controlled view directly) must not silently drop a
  // dirty edit either: stash it as a safety net, revert the view, and ask.
  useEffect(()=>{
    const prev=prevViewRef.current;
    if(prev===view){expectedViewRef.current=null;return;}
    prevViewRef.current=view;
    if(expectedViewRef.current===view){expectedViewRef.current=null;return;}
    const snap=editSnapshotRef.current;
    const dirty=!!snap.editingForId&&!!snap.profile&&formSnapshot(snap.draft)!==formSnapshot(draftFrom(snap.profile));
    if(dirty&&(view==="groups"||snap.selectedId!==snap.editingForId)){
      stashCurrentEdit();
      expectedViewRef.current=prev;
      if(controlledView===undefined)setLocalView(prev);else onViewChange?.(prev);
      setPendingSwitch({kind:"view",view});
      setConfirmingDiscard(true);
    }
  },[view,controlledView,onViewChange,stashCurrentEdit]);
  useEffect(()=>{if(!selectedId){setProfile(null);setTimeline([]);setTimelineHasMore(false);const next=empty();setDraft(next);draftRef.current=next;return;}const preserveSuggestions=preserveSuggestionsForId.current===selectedId;preserveSuggestionsForId.current=null;const preserveDraft=preserveDraftForId.current===selectedId;preserveDraftForId.current=null;let active=true;void Promise.all([mailClient.getContactProfile(selectedId),mailClient.contactTimeline(selectedId,0,20,accountId??undefined)]).then(([item,events])=>{if(!active)return;setProfile(item);setTimeline(events);setTimelineHasMore(events.length===20);const stash=stashedEdit;if(stash&&stash.contactId===selectedId&&item&&stashRestoreReadyRef.current){stashedEdit=null;const next={...stash.draft};setDraft(next);draftRef.current=next;setRevealedFields([...stash.revealedFields]);activeFieldRef.current=stash.activeField;editOriginRef.current="button";setEditingForId(selectedId);}else{if(stash&&stash.contactId===selectedId&&!item&&stashRestoreReadyRef.current)stashedEdit=null;if(!preserveDraft){const next=item?draftFrom(item):empty();setDraft(next);draftRef.current=next;setRevealedFields([]);}else setEditingForId(current=>current!==null&&current!==selectedId?selectedId:current);}if(!preserveSuggestions){setSuggestions([]);setMoreEmailsAvailable(false);setEmailsReviewed(0);setEnrichNotice(null);}}).catch(reason=>{if(active)setError(errorMessage(reason));});return()=>{active=false;};},[selectedId,accountId,profileRevision]);
  const setField=(field:keyof SaveContactRequest,value:unknown)=>setDraft(current=>{const next={...current,[field]:value};draftRef.current=next;return next;});
  // Editing is entered on purpose (Enter on a row, the Edit button, a field
  // click, an Add button, or a suggestion) and left with Escape, Done, Save,
  // or Discard. Focus returns to the row or the Edit button it started from.
  const editing=editingForId!==null&&editingForId===selectedId;
  const requestFocus=(field:FocusField)=>setFocusRequest({field,nonce:++focusNonceRef.current});
  const restoreEditFocus=()=>{const origin=editOriginRef.current;requestAnimationFrame(()=>{(origin==="list"?selectedItemRef.current:editButtonRef.current)?.focus();});};
  const enterEdit=(field:FocusField|null,origin:"list"|"button",contactId?:string)=>{const id=contactId??selectedId;if(!id)return;editOriginRef.current=origin;setEditingForId(id);setConfirmingDiscard(false);setSaveError(null);if(field)requestFocus(field);};
  const clearStashFor=(id:string|null)=>{if(id&&stashedEdit&&stashedEdit.contactId===id)stashedEdit=null;};
  const exitEdit=()=>{clearStashFor(editingForId);setEditingForId(null);setConfirmingDiscard(false);setPendingSwitch(null);setSaveError(null);restoreEditFocus();};
  // Switching contact or view while dirty asks first, through the same inline
  // confirm Escape uses; the pending target runs only after Discard.
  const confirmDiscardSwitch=(pending:PendingSwitch)=>{setPendingSwitch(pending);setConfirmingDiscard(true);};
  const cancelDiscardConfirm=()=>{setPendingSwitch(null);setConfirmingDiscard(false);requestFocus(activeFieldRef.current);};
  const selectContact=(id:string|null)=>{if(id&&editing&&unsaved&&id!==selectedId){confirmDiscardSwitch({kind:"select",id});return;}mountRestorePendingRef.current=false;stashRestoreReadyRef.current=true;setSelectedId(id);setEditingForId(null);setConfirmingDiscard(false);setPendingSwitch(null);setSaveError(null);setFocusRequest(null);};
  const enterContactRow=(id:string)=>{if(editing&&unsaved&&id!==selectedId){confirmDiscardSwitch({kind:"enter",id});return;}selectContact(id);enterEdit("displayName","list",id);};
  const save=async()=>{if(busy||!editing)return;const current=draftRef.current;setBusy(true);setSaveError(null);try{const saved=await mailClient.saveContactProfile({...current,addresses:current.addresses.map(value=>value.trim()).filter(Boolean),links:current.links.map(value=>value.trim()).filter(Boolean),phone:current.phone?.trim()||null,birthday:current.birthday?.trim()||null});setProfile(saved);setDraft({...saved});draftRef.current={...saved};clearStashFor(current.id);setSelectedId(saved.id);setEditingForId(null);setConfirmingDiscard(false);setPendingSwitch(null);setSaveError(null);restoreEditFocus();onSaved();await load(saved);void loadKeepInTouch();}catch(reason){setSaveError(errorMessage(reason));}finally{setBusy(false);}};
  const toggleFavorite=async()=>{
    if(!profile){setField("favorite",!draft.favorite);return;}
    setBusy(true);setError(null);
    try{
      const saved=await mailClient.saveContactProfile({...profile,favorite:!profile.favorite});
      setProfile(saved);
      setDraft(current=>({...current,id:saved.id,favorite:saved.favorite}));
      setProfiles(current=>[...current.filter(item=>item.id!==profile.id&&item.id!==saved.id),{...saved,sentCount:current.find(item=>item.id===profile.id)?.sentCount??saved.sentCount,receivedCount:current.find(item=>item.id===profile.id)?.receivedCount??saved.receivedCount,lastInteractedAt:current.find(item=>item.id===profile.id)?.lastInteractedAt??saved.lastInteractedAt}]);
      if(saved.id!==selectedId){preserveDraftForId.current=saved.id;preserveSuggestionsForId.current=saved.id;setSelectedId(saved.id);}
    }catch(reason){setError(errorMessage(reason));}finally{setBusy(false);}
  };
  const discard=()=>{if(profile){const next=draftFrom(profile);setDraft(next);draftRef.current=next;}exitEdit();};
  const discardAndProceed=()=>{const pending=pendingSwitch;if(!pending){discard();return;}stashRestoreReadyRef.current=true;clearStashFor(editingForId);if(profile){const next=draftFrom(profile);setDraft(next);draftRef.current=next;}setEditingForId(null);setConfirmingDiscard(false);setPendingSwitch(null);setSaveError(null);setFocusRequest(null);if(pending.kind==="select")setSelectedId(pending.id);else if(pending.kind==="enter"){setSelectedId(pending.id);editOriginRef.current="list";setEditingForId(pending.id);requestFocus("displayName");}else if(pending.kind==="view")changeView(pending.view);else if(pending.kind==="openGroup"){changeView("groups");setSelectedGroupId(pending.id);}else{changeView("all");setAllSelectedId(pending.id);}};
  const revealField=(field:OptionalField)=>{if(!editing)enterEdit(field,"button");else requestFocus(field);setRevealedFields(current=>current.includes(field)?current:[...current,field]);};
  // Keep the request until the field renders: entering edit mode or revealing
  // a field commits after the request, and a profile may still be loading.
  useEffect(()=>{if(!editing||!focusRequest)return;const root=editorRef.current;if(!root)return;const field=focusRequest.field;const target=field==="displayName"?root.querySelector<HTMLElement>(".contact-name-input"):field==="role"?root.querySelector<HTMLElement>('[aria-label="Role"]'):field==="addresses"?root.querySelector<HTMLElement>('[aria-label="Email Addresses"]'):root.querySelector<HTMLElement>(`[data-contact-field="${field}"] input,[data-contact-field="${field}"] textarea`);if(!target)return;setFocusRequest(null);target.focus();},[editing,focusRequest,revealedFields,profile?.id]);
  useEffect(()=>{if(confirmingDiscard)keepEditingRef.current?.focus();},[confirmingDiscard,pendingSwitch]);
  useEffect(()=>{if(!focusSelectedRowRef.current)return;const row=selectedItemRef.current;if(!row)return;focusSelectedRowRef.current=false;row.focus();},[profiles,selectedId]);
  // View tabs ask before leaving a dirty edit. In the Groups view the editor
  // is not rendered, so a hidden dirty edit (restored on a Groups mount) is
  // stashed instead and restored when its contact is next selected; switching
  // to a view whose selection is the editing contact just reveals the editor.
  const requestViewChange=(next:ContactsView)=>{if(next===view)return;mountRestorePendingRef.current=false;if(editing&&unsaved){if(view!=="groups"){confirmDiscardSwitch({kind:"view",view:next});return;}const targetId=next==="all"?allSelectedId:next==="keepInTouch"?kitSelectedId:selectedId;if(targetId!==editingForId){stashCurrentEdit();setEditingForId(null);setConfirmingDiscard(false);setPendingSwitch(null);}}changeView(next);};
  const startNewGroup=()=>{changeView("groups");setCreatingGroup(true);};
  const startNew=()=>{if(view==="groups")changeView("all");setCreating(true);};
  const onNewContactCreated=(saved:ContactProfile)=>{setCreating(false);setEditingForId(null);setConfirmingDiscard(false);setSaveError(null);focusSelectedRowRef.current=true;setSelectedId(saved.id);onSaved();void load(saved);void loadKeepInTouch();};
  const deleteProfile=async()=>{if(!profile||profile.id.startsWith("derived:"))return;if(!confirmDelete){setConfirmDelete(true);return;}try{await mailClient.deleteContactProfile(profile.id);clearStashFor(profile.id);setKitProfiles(current=>current.filter(item=>item.id!==profile.id));void loadKeepInTouch();setConfirmDelete(false);setSelectedId(null);setProfile(null);setEditingForId(null);await load();void loadGroups();}catch(reason){setError(errorMessage(reason));}};
  const enrich=async(searchMore=false)=>{if(!selectedId)return;const emptyFields=CONTACT_ENRICH_FIELDS.filter(field=>enrichFieldIsEmpty(draft,field));if(!emptyFields.length){setEnrichNotice({text:"Every contact field already has a value.",failed:true});return;}setEnriching(true);setEnrichNotice(null);try{const config=readAiRequestConfig("enhancing a contact","contactEnrichment");const result=await mailClient.enrichContact(selectedId,config.provider,config.model,config.endpoint,emptyFields,searchMore,accountId??undefined,config.reasoning);if(searchMore){setSuggestions(current=>[...current,...result.suggestions.filter(item=>!current.some(existing=>existing.field===item.field&&existing.value===item.value))]);setEmailsReviewed(current=>current+result.messagesReviewed);if(!result.suggestions.length)setEnrichNotice({text:"No additional profile details were found.",failed:false});}else{setSuggestions(result.suggestions);setEmailsReviewed(result.messagesReviewed);if(!result.suggestions.length)setEnrichNotice({text:"No supported profile details were found in the available emails.",failed:false});}setMoreEmailsAvailable(result.hasMore);}catch(reason){setEnrichNotice({text:errorMessage(reason),failed:true});}finally{setEnriching(false);}};
  // A suggestion only fills the draft: it enters edit mode with the value
  // unsaved and its field focused, and never saves on its own.
  const applySuggestion=(item:ContactFieldSuggestion)=>{if(!enrichFieldIsEmpty(draft,item.field))return;const next={...draft};if(item.field==="link")next.links=[...new Set([...next.links,item.value])];else next[item.field]=item.value;setDraft(next);draftRef.current=next;const fieldMap:Record<ContactFieldSuggestion["field"],FocusField>={displayName:"displayName",role:"role",company:"company",phone:"phone",location:"location",bio:"bio",link:"links"};if(item.field!=="displayName"&&item.field!=="role")setRevealedFields(current=>current.includes(fieldMap[item.field] as OptionalField)?current:[...current,fieldMap[item.field] as OptionalField]);enterEdit(fieldMap[item.field],"button");};
  const loadOlder=async()=>{if(!selectedId)return;try{const next=await mailClient.contactTimeline(selectedId,timeline.length,20,accountId??undefined);setTimeline(current=>[...current,...next]);setTimelineHasMore(next.length===20);}catch(reason){setError(errorMessage(reason));}};
  const avatar=photoUrl(draft.photoData);const initial=(draft.displayName||draft.addresses[0]||"?").trim().slice(0,1).toLocaleUpperCase();
  const scopedProfile=profiles.find(item=>item.id===profile?.id)??profile;
  const lastContact=scopedProfile&&profile?lastTouchAt({lastInteractedAt:scopedProfile.lastInteractedAt,keepInTouch:profile.keepInTouch}):null;
  const unsaved=!!profile&&formSnapshot(draft)!==formSnapshot(draftFrom(profile));
  dirtyEditingRef.current=editing&&unsaved;
  editSnapshotRef.current={editingForId,selectedId,profile,draft,revealedFields};
  useEffect(() => {
    const refresh = () => { if (!unsaved) { void load(); setProfileRevision(value => value + 1); } };
    window.addEventListener("threestrands:system-contacts-changed", refresh);
    const unlisten = "__TAURI_INTERNALS__" in window ? listenNativeEvent("system-contacts-changed", refresh) : null;
    return () => { window.removeEventListener("threestrands:system-contacts-changed", refresh); unlisten?.(); };
  }, [load, unsaved]);
  const showField=(field:OptionalField)=>revealedFields.includes(field)||optionalFieldHasValue(draft,field)||(!!profile&&optionalFieldHasValue(draftFrom(profile),field));
  const hiddenFields=OPTIONAL_FIELDS.filter(item=>!showField(item.field));
  const trackActiveField=(event:React.FocusEvent<HTMLDivElement>)=>{const target=event.target as HTMLElement;const slot=target.closest<HTMLElement>("[data-contact-field]");if(slot?.dataset.contactField){activeFieldRef.current=slot.dataset.contactField as FocusField;return;}const label=target.getAttribute("aria-label");if(label==="Name")activeFieldRef.current="displayName";else if(label==="Role")activeFieldRef.current="role";else if(label==="Email Addresses")activeFieldRef.current="addresses";};
  // The compose scope suspends global commands while editing, so the editor
  // handles its own keys: Mod+Enter saves, Escape leaves (asking first when
  // dirty). Events from a modal above the editor (portaled, but bubbling
  // through this tree) are left to that modal.
  const onProfileKeyDown=(event:React.KeyboardEvent<HTMLDivElement>)=>{
    const target=event.target as HTMLElement;
    if(target.closest('[data-shortcut-scope="modal"],[data-shortcut-scope="palette"]'))return;
    if(!editing){
      if(event.key==="Enter"&&!event.metaKey&&!event.ctrlKey&&!event.altKey&&!event.shiftKey&&event.target===event.currentTarget){event.preventDefault();enterEdit("displayName","button");}
      return;
    }
    if((event.metaKey||event.ctrlKey)&&event.key==="Enter"){event.preventDefault();event.stopPropagation();void save();return;}
    if(event.key!=="Escape")return;
    event.preventDefault();event.stopPropagation();
    if(confirmingDiscard){cancelDiscardConfirm();return;}
    if(unsaved){setConfirmingDiscard(true);return;}
    exitEdit();
  };
  // Reference material and AI help sit in a rail beside the form, like the
  // context panel beside an open email.
  const sidePanel=useSidePanel({view:"Contacts",pane:"contacts",panel:contactsSidePanel});
  const railStyle={"--side-panel-width":`${sidePanel.size.width}px`} as CSSProperties;
  const commitments = useContactCommitments(profile?.id === selectedId && view !== "groups" ? selectedId : null, accountId, profile?.addresses ?? [], commitmentsRefreshKey);
  const commitmentCard = profile && commitments ? <ContactCommitments {...commitments} onOpenTask={onOpenTask} onOpenThread={onOpenThread}/> : null;
  const showRail=!!profile&&(aiEnabled||timeline.length>0||commitmentCard||noteMentions.rows.length>0||!!noteMentions.error);
  // A suggestion disappears the moment its field is filled in, so one can
  // never overwrite typing the user did while enrichment was running.
  const visibleSuggestions=suggestions.filter(item=>enrichFieldIsEmpty(draft,item.field));
  const orderedProfiles=useMemo(()=>[...profiles].sort((a,b)=>Number(b.favorite)-Number(a.favorite)||Date.parse(b.lastInteractedAt??"")-Date.parse(a.lastInteractedAt??"")||(a.displayName||a.addresses[0]||"").localeCompare(b.displayName||b.addresses[0]||"",undefined,{sensitivity:"base"})),[profiles]);
  const favoriteProfiles=orderedProfiles.filter(item=>item.favorite);const recentProfiles=orderedProfiles.filter(item=>!item.favorite);
  const needle=query.trim().toLocaleLowerCase();
  const kitGroups=useMemo(()=>{const now=new Date();const visible=kitProfiles.filter(item=>matchesQuery(item,needle));return {
    reminders:KEEP_IN_TOUCH_GROUPS.map(group=>({...group,items:visible.filter(item=>keepInTouchStatus(item.keepInTouchDueAt,now)===group.status)})).filter(group=>group.items.length),
    birthdays:visible.flatMap(item=>{const next=item.birthday?nextBirthday(item.birthday,now):null;return next&&next.daysAway<=UPCOMING_BIRTHDAY_DAYS?[{item,daysAway:next.daysAway}]:[];}).sort((a,b)=>a.daysAway-b.daysAway).map(entry=>entry.item),
  };},[kitProfiles,needle]);
  const dueCount=kitProfiles.filter(item=>isKeepInTouchDue(item)).length;
  const navigableProfiles=useMemo(()=>view==="all"?orderedProfiles:view==="groups"?[]:[...new Map([...kitGroups.reminders.flatMap(group=>group.items),...kitGroups.birthdays].map(item=>[item.id,item])).values()],[view,orderedProfiles,kitGroups]);
  useEffect(()=>{
    if(view!=="keepInTouch"||!kitLoaded)return;
    setKitSelectedId(current=>{if(dirtyEditingRef.current&&current)return current;if(current&&kitProfiles.some(item=>item.id===current))return current;if(mountRestorePendingRef.current&&stashedEdit&&stashedEdit.contactId===current){mountRestorePendingRef.current=false;return current;}return navigableProfiles[0]?.id??null;});
  },[view,kitLoaded,kitProfiles,navigableProfiles,setKitSelectedId]);
  // Arrow-key navigation is centralized via workspace commands (contacts.next/previous),
  // not window listeners (DESIGN: central command registry).
  const navigableProfilesRef=useRef(navigableProfiles);navigableProfilesRef.current=navigableProfiles;
  const selectedIdRef=useRef(selectedId);selectedIdRef.current=selectedId;
  const visibleGroups=useMemo(()=>filterGroups(groups,needle),[groups,needle]);
  const selectedGroup=groups.find(item=>item.id===selectedGroupId)??null;
  const profileGroups=profile?groupsForContact(groups,profile.id):[];
  const visibleGroupsRef=useRef(visibleGroups);visibleGroupsRef.current=visibleGroups;
  const selectedGroupIdRef=useRef(selectedGroupId);selectedGroupIdRef.current=selectedGroupId;
  const groupsNavActive=view==="groups";
  // Helpers for the centralized workspace commands — kept after the memos so the registry sees live lists.
  const contactsNext=()=>{ if(groupsNavActive){ const items=visibleGroupsRef.current; if(!items.length)return; const idx=items.findIndex(item=>item.id===selectedGroupIdRef.current); const next=items[Math.min(items.length-1, idx+1)]; if(next) setSelectedGroupId(next.id); } else { const items=navigableProfilesRef.current; if(!items.length)return; const idx=items.findIndex(item=>item.id===selectedIdRef.current); const next=items[Math.min(items.length-1, idx+1)]; if(next) selectContact(next.id); } };
  const contactsPrevious=()=>{ if(groupsNavActive){ const items=visibleGroupsRef.current; if(!items.length)return; const idx=items.findIndex(item=>item.id===selectedGroupIdRef.current); const next=items[Math.max(0, idx-1)]; if(next) setSelectedGroupId(next.id); } else { const items=navigableProfilesRef.current; if(!items.length)return; const idx=items.findIndex(item=>item.id===selectedIdRef.current); const next=items[Math.max(0, idx-1)]; if(next) selectContact(next.id); } };
  // A controlled view only asks the app to switch: the app-held state then
  // flows back as a prop change, which the dirty-edit guard above intercepts
  // exactly as it did when Tab cycling set the view from App. Uncontrolled
  // renders switch locally through changeView.
  const cycleContactsView=(direction:-1|1)=>{const next=adjacentContactsView(view,direction);if(controlledView!==undefined)onViewChange?.(next);else changeView(next);};
  useWorkspaceCommands("contacts", {
    "contacts.nextView": () => cycleContactsView(1),
    "contacts.previousView": () => cycleContactsView(-1),
    "contacts.search": () => requestAnimationFrame(() => searchRef.current?.focus()),
    ...(!busy && !unsaved ? {
      "contacts.new": startNew,
      "contacts.newGroup": startNewGroup,
    } : {}),
    // Registered only while editing, so the palette offers Save Contact only then.
    ...(editing && view !== "groups" ? { "contacts.save": () => { if (!busy && unsaved) void save(); } } : {}),
    "contacts.next": () => contactsNext(),
    "contacts.previous": () => contactsPrevious(),
  });
  const openContact=(id:string)=>{mountRestorePendingRef.current=false;stashRestoreReadyRef.current=true;if(editing&&unsaved&&id!==editingForId){if(view!=="groups"){confirmDiscardSwitch({kind:"open",id});return;}stashCurrentEdit();}if(id===editingForId){changeView("all");setAllSelectedId(id);return;}changeView("all");setAllSelectedId(id);setEditingForId(null);setConfirmingDiscard(false);setPendingSwitch(null);setSaveError(null);setFocusRequest(null);};
  const openGroup=(id:string)=>{if(editing&&unsaved&&view!=="groups"){confirmDiscardSwitch({kind:"openGroup",id});return;}changeView("groups");setSelectedGroupId(id);};
  useEffect(()=>{selectedItemRef.current?.scrollIntoView?.({block:"nearest"});},[selectedId]);
  const listSize=useContactListWidth();
  const sky = useWorkspaceBackdrop("contacts");
  const readAvatar=profile?photoUrl(profile.photoData):null;
  const readInitial=profile?(profile.displayName||profile.addresses[0]||"?").trim().slice(0,1).toLocaleUpperCase():"?";
  // Clicking a read field's value enters edit mode with that field focused.
  const readField=(label:string,field:FocusField,value:ReactNode,wide=false,multiline=false)=><div key={label} className={`contact-read-field${wide?" wide":""}`} onClick={()=>enterEdit(field,"button")}><span className="contact-read-field-label">{label}</span><span className={`contact-read-field-value${multiline?" multiline":""}`}>{value}</span></div>;
  const profileActions=<div className="contact-profile-actions">{confirmDelete?<div className="contact-delete-confirm"><span>Delete this profile?</span><button type="button" className="btn btn-sm" onClick={()=>setConfirmDelete(false)}>Cancel</button><button type="button" className="btn btn-sm btn-danger" onClick={()=>void deleteProfile()}>Confirm</button></div>:<><button type="button" className="btn-icon" aria-label="Favorite Contact" aria-pressed={draft.favorite} disabled={busy} onClick={()=>void toggleFavorite()}><Heart size={ICON_SIZE.lg} fill={draft.favorite?"currentColor":"none"}/></button>{!editing?<button ref={editButtonRef} type="button" className="btn-icon" aria-label="Edit Contact" title={`Edit Contact (${formatShortcut("Enter")})`} aria-keyshortcuts="Enter" onClick={()=>enterEdit("displayName","button")}><Pencil size={ICON_SIZE.lg}/></button>:null}{profile&&!profile.id.startsWith("derived:")?<button type="button" className="btn-icon" aria-label="Delete Contact" onClick={()=>void deleteProfile()}><Trash size={ICON_SIZE.lg}/></button>:null}</>}</div>;
  return <section className="contacts-workspace" aria-label="Contacts">
    {merging?<MergeContactsDialog contacts={profiles.filter(item=>checkedIds.includes(item.id))} onClose={()=>setMerging(false)} onMerged={merged=>{if(stashedEdit&&stashedEdit.contactId!==merged.id&&checkedIds.includes(stashedEdit.contactId))stashedEdit=null;setMerging(false);setProfileRevision(current=>current+1);stopSelecting();setProfile(merged);setDraft(draftFrom(merged));setEditingForId(null);setSelectedId(merged.id);void load(merged);void loadKeepInTouch();void loadGroups();onSaved();}}/>:null}
    <header className="contacts-header" data-sky={sky.skyAttr}>{sky.backdrop}<div><span className="eyebrow">Address book <AccountScopeChip accountId={accountId}/></span><h1>Contacts</h1></div><div className="contacts-header-actions"><ContactManagement hasUnsavedChanges={unsaved} addresses={profile?.addresses??[]} onChanged={()=>{void load();void loadKeepInTouch();void loadGroups();onSaved();}}/><button type="button" className="btn" title={unsaved?"Save or discard this contact's changes first":`New group (${formatShortcut("Shift+g")})`} aria-keyshortcuts="Shift+G" disabled={unsaved} onClick={startNewGroup}><Users size={ICON_SIZE.md}/>New Group</button><button type="button" className="btn" title={unsaved?"Save or discard this contact's changes first":`New contact (${formatShortcut("Shift+n")})`} aria-keyshortcuts="Shift+N" disabled={unsaved} onClick={startNew}><Plus size={ICON_SIZE.md}/>New Contact</button></div></header>
    <div className="contacts-workspace-body" style={{ "--contact-list-width": `${listSize.width}px` } as CSSProperties}>
      <div className="contacts-list-pane"><PanelResizeHandle {...listSize} label="Resize contact list" controlsId="contact-list-panel" title="Drag to resize the contact list. Use arrow keys to adjust; double-click to reset."/>
      <aside id="contact-list-panel" className="contacts-list-panel" aria-label="Contact list">
        <div className="segmented contacts-view-switch" role="tablist" aria-label="Contact Views"><button type="button" className="segment" role="tab" aria-selected={view==="all"} data-mailbox-tab-shortcut onClick={()=>requestViewChange("all")}>All Contacts</button><button type="button" className="segment" role="tab" aria-selected={view==="keepInTouch"} data-mailbox-tab-shortcut onClick={()=>requestViewChange("keepInTouch")}>Keep in Touch{dueCount?<span className="contacts-view-count" aria-label={`${dueCount} due`}>{dueCount}</span>:null}</button><button type="button" className="segment" role="tab" aria-selected={view==="groups"} data-mailbox-tab-shortcut onClick={()=>requestViewChange("groups")}>Groups</button></div>
        <label className="contacts-search"><Search size={ICON_SIZE.md}/><input ref={searchRef} {...SEARCH_INPUT_ATTRIBUTES} aria-label={view==="groups"?"Search Groups":"Search Contacts"} placeholder={view==="groups"?"Search groups":"Search contacts"} value={query} data-mailbox-tab-shortcut onChange={event=>setQuery(event.target.value)} onKeyDown={event=>{if(event.key!=="Escape")return;event.preventDefault();event.stopPropagation();setQuery("");if(selectedItemRef.current)selectedItemRef.current.focus();else event.currentTarget.blur();}}/><kbd>/</kbd></label>
        {view==="all"?<div className="contacts-list-toolbar"><p className="contacts-sort-hint">Favorites first · then recent activity</p><button type="button" className="btn-link contacts-select-toggle" aria-pressed={selecting} onClick={()=>selecting?stopSelecting():setSelecting(true)}>{selecting?"Done":"Select"}</button></div>:view==="keepInTouch"?<p className="contacts-sort-hint">Soonest reminder first · email either way counts as contact</p>:null}
        {selecting?<div className="contacts-bulk-bar"><span>{checkedIds.length} selected</span><MoreActionsMenu label="Keep in Touch…" icon={<span>Keep in Touch…</span>} disabled={busy||!checkedIds.length} actions={[{label:"Off",disabled:busy,onSelect:()=>void applyBulkFrequency("off")},...KEEP_IN_TOUCH_FREQUENCIES.map(item=>({label:item.label,disabled:busy,onSelect:()=>void applyBulkFrequency(String(item.days))}))]}/><button type="button" className="btn btn-sm" disabled={busy||!checkedIds.length} onClick={()=>setGroupPicker({contactIds:checkedIds,source:"bulk"})}>Add to Group…</button><button type="button" className="btn btn-sm" disabled={busy||unsaved||checkedIds.length<2||checkedIds.length>51||checkedIds.some(id=>id.startsWith("derived:"))} title="Select 2 to 51 saved contacts and save any edits first" onClick={()=>setMerging(true)}>Merge…</button></div>:null}
        {bulkNotice?<p className="contacts-status" role="status">{bulkNotice}</p>:null}
        {loading&&view==="all"?<p className="contacts-status">Loading contacts…</p>:null}{error?<p className="contacts-error" role="alert">{error}</p>:null}
        {view==="all"?<div className="contacts-list">{favoriteProfiles.length?<section className="contact-list-group" aria-label="Favorites"><h2>Favorites</h2>{favoriteProfiles.map(item=><ContactListItem key={item.id} item={item} selected={selectedId===item.id} itemRef={selectedId===item.id?selectedItemRef:undefined} checked={selecting?checkedIds.includes(item.id):undefined} onToggleChecked={()=>toggleChecked(item.id)} onSelect={()=>selectContact(item.id)} onEnter={()=>enterContactRow(item.id)}/>)}</section>:null}{recentProfiles.length?<section className="contact-list-group" aria-label="Recent contacts"><h2>Recent</h2>{recentProfiles.map(item=><ContactListItem key={item.id} item={item} selected={selectedId===item.id} itemRef={selectedId===item.id?selectedItemRef:undefined} checked={selecting?checkedIds.includes(item.id):undefined} onToggleChecked={()=>toggleChecked(item.id)} onSelect={()=>selectContact(item.id)} onEnter={()=>enterContactRow(item.id)}/>)}</section>:null}</div>
        :view==="groups"?<ContactGroupList groups={visibleGroups} selectedId={selectedGroupId} busy={busy} searching={!!needle} creating={creatingGroup} error={error} onCreatingChange={setCreatingGroup} onSelect={setSelectedGroupId} onCreate={createGroup}/>
        :<div className="contacts-list">{kitGroups.reminders.map(group=><section key={group.status} className={`contact-list-group kit-${group.status}`} aria-label={group.label}><h2>{group.label}</h2>{group.items.map(item=><ContactListItem key={item.id} item={item} detail={item.keepInTouch.intervalDays!==null&&item.keepInTouchDueAt?`${frequencyLabel(item.keepInTouch.intervalDays)} · ${describeDue(item.keepInTouchDueAt)}`:undefined} selected={selectedId===item.id} itemRef={selectedId===item.id?selectedItemRef:undefined} onSelect={()=>selectContact(item.id)} onEnter={()=>enterContactRow(item.id)}/>)}</section>)}{kitGroups.birthdays.length?<section className="contact-list-group" aria-label="Upcoming Birthdays"><h2>Upcoming Birthdays</h2>{kitGroups.birthdays.map(item=><ContactListItem key={item.id} item={item} detail={describeBirthday(item.birthday??"")} showDue={false} selected={selectedId===item.id} onSelect={()=>selectContact(item.id)} onEnter={()=>enterContactRow(item.id)}/>)}</section>:null}</div>}
        {view==="all"&&!loading&&profiles.length===0?<p className="contacts-empty">No contacts found. People you email will appear here.</p>:null}
        {view==="keepInTouch"&&!kitGroups.reminders.length&&!kitGroups.birthdays.length?<p className="contacts-empty">{needle?"No reminders match this search.":"No keep-in-touch reminders yet. Choose a frequency on a contact, or use Select in All Contacts to set one for several people at once."}</p>:null}
      </aside></div>
      <section className="contact-profile-panel" aria-label="Contact details">
        {view==="groups"?selectedGroup?<div className={`contact-profile-layout has-rail${sidePanel.collapsed?" side-panel-collapsed":""}`} style={railStyle}><div className="contact-profile-main"><div className="contact-profile-column"><ContactGroupDetail key={selectedGroup.id} group={selectedGroup} profiles={bookProfiles} busy={busy} error={error} onOpenContact={openContact} onCompose={onCompose} onUpdate={changes=>updateGroup(selectedGroup.id,changes)} onDelete={()=>deleteGroup(selectedGroup.id)} onAddMembers={(contactIds,emails)=>addToGroup(selectedGroup.id,contactIds,emails)} onRemoveMember={contactId=>removeFromGroup(selectedGroup.id,contactId)}/></div></div><SidePanelControls panel={sidePanel} label="Group context" controlsId={CONTACTS_SIDE_PANEL_ID}/><aside id={CONTACTS_SIDE_PANEL_ID} hidden={sidePanel.collapsed} className="contact-context-rail" aria-label="Group context"><GroupRecentEmails key={JSON.stringify([selectedGroup.id,selectedGroup.memberIds,accountId,profileRevision])} groupId={selectedGroup.id} accountId={accountId} onOpenThread={onOpenThread}/></aside></div>
        :<div className="contacts-empty-state"><ContactRound size={ICON_SIZE.display}/><p>{groups.length?"Select a group to see its members":"Create a group to email several people at once"}</p></div>
        :profile?<div className={`contact-profile-layout${showRail?` has-rail${sidePanel.collapsed?" side-panel-collapsed":""}`:""}`} style={showRail?railStyle:undefined}><div className="contact-profile-main"><div className="contact-profile-column">
          <div ref={editorRef} data-shortcut-scope={editing?"compose":undefined} tabIndex={-1} onKeyDown={onProfileKeyDown} onFocus={trackActiveField}>
          {editing?<>
          <div className="contact-profile-top"><div className="contact-identity"><label className="contact-avatar large" title="Contact photo">{avatar?<img src={avatar} alt=""/>:<span>{initial||<UserRound/>}</span>}<input type="file" accept="image/avif,image/gif,image/jpeg,image/png,image/webp" aria-label="Upload Contact Photo" onChange={event=>{const file=event.target.files?.[0];if(!file)return;void (async()=>{try{setField("photoData",await encodePhoto(file));}catch(reason){setError(errorMessage(reason));}})();}}/></label><div><input className="contact-name-input" aria-label="Name" placeholder="Name" value={draft.displayName??""} onChange={event=>setField("displayName",event.target.value)}/><input aria-label="Role" placeholder="Role or title" value={draft.role??""} onChange={event=>setField("role",event.target.value)}/>{scopedProfile?<p className="contact-identity-meta">{[`${scopedProfile.sentCount} sent`,`${scopedProfile.receivedCount} received`,lastContact?`Last contact ${formatKeepInTouchDate(lastContact)}`:null].filter(Boolean).join(" · ")}</p>:null}</div></div>
            {profileActions}</div>
          <div className="contact-editor-grid"><ContactAddressField addresses={draft.addresses} disabled={busy} onChange={addresses=>setField("addresses",addresses)}/>
            {showField("phone")?<label data-contact-field="phone">Phone<input type="tel" autoComplete="tel" placeholder="+1 (555) 123-4567" maxLength={64} value={draft.phone??""} onChange={event=>setField("phone",event.target.value)}/></label>:null}
            {showField("company")?<label data-contact-field="company">Company<input value={draft.company??""} onChange={event=>setField("company",event.target.value)}/></label>:null}
            {showField("location")?<div data-contact-field="location" className="contact-field-slot"><LocationField visibleLabel placeholder="" value={draft.location??""} onChange={location=>setField("location",location)}/></div>:null}
            {showField("birthday")?<label data-contact-field="birthday">Birthday<input value={draft.birthday??""} placeholder="MM-DD or YYYY-MM-DD" inputMode="numeric" maxLength={10} onChange={event=>setField("birthday",event.target.value)}/></label>:null}
            {showField("links")?<div data-contact-field="links" className="contact-field-slot"><ContactLinksField links={draft.links} disabled={busy} onChange={links=>setField("links",links)}/></div>:null}
            {showField("bio")?<label data-contact-field="bio" className="wide">About<GrowingTextarea value={draft.bio??""} onChange={event=>setField("bio",event.target.value)}/></label>:null}
            {showField("notes")?<label data-contact-field="notes" className="wide">Notes<GrowingTextarea value={draft.notes??""} onChange={event=>setField("notes",event.target.value)}/></label>:null}
            {hiddenFields.length?<div className="contact-add-fields">{hiddenFields.map(item=><button type="button" className="btn btn-sm" key={item.field} aria-label={`Add ${item.label.toLocaleLowerCase()}`} onClick={()=>revealField(item.field)}><Plus size={ICON_SIZE.sm}/>{item.label}</button>)}</div>:null}
          </div>
          </>:<>
          <div className="contact-profile-top"><div className="contact-identity"><div className="contact-avatar large">{readAvatar?<img src={readAvatar} alt=""/>:<span>{readInitial}</span>}</div><div><h2 className="contact-profile-name" onClick={()=>enterEdit("displayName","button")}>{profile.displayName||profile.addresses[0]}</h2>{profile.role?<p className="contact-read-role" onClick={()=>enterEdit("role","button")}>{profile.role}</p>:null}{scopedProfile?<p className="contact-identity-meta">{[`${scopedProfile.sentCount} sent`,`${scopedProfile.receivedCount} received`,lastContact?`Last contact ${formatKeepInTouchDate(lastContact)}`:null].filter(Boolean).join(" · ")}</p>:null}</div></div>
            {profileActions}</div>
          <div className="contact-editor-grid contact-read-grid">
            {profile.addresses.length?readField("Emails","addresses",<ContactReadAddresses addresses={profile.addresses}/>):null}
            {profile.phone?.trim()?readField("Phone","phone",profile.phone):null}
            {profile.company?.trim()?readField("Company","company",profile.company):null}
            {profile.location?.trim()?readField("Location","location",profile.location):null}
            {profile.birthday?.trim()?readField("Birthday","birthday",profile.birthday):null}
            {profile.links.length?readField("Links","links",<>{profile.links.map(link=><a key={link} href={link} target="_blank" rel="noreferrer" onClick={event=>event.stopPropagation()}>{link}</a>)}</>):null}
            {profile.bio?.trim()?readField("About","bio",profile.bio,true,true):null}
            {profile.notes?.trim()?readField("Notes","notes",profile.notes,true,true):null}
            {hiddenFields.length?<div className="contact-add-fields">{hiddenFields.map(item=><button type="button" className="btn btn-sm" key={item.field} aria-label={`Add ${item.label.toLocaleLowerCase()}`} onClick={()=>revealField(item.field)}><Plus size={ICON_SIZE.sm}/>{item.label}</button>)}</div>:null}
          </div>
          </>}
          {profile?<KeepInTouchSection profile={profile} onChanged={onSectionChanged}/>:null}
          {profile?<ContactGroupsSection groups={profileGroups} busy={busy} onOpenGroup={openGroup} onAdd={()=>setGroupPicker({contactIds:[profile.id],source:"profile"})} onRemove={groupId=>removeFromGroup(groupId,profile.id)}/>:null}
          {editing&&profile?.id.startsWith("derived:mac:") ? <p className="settings-hint">From Mac Contacts. Changes saved here create an independent ThreeStrands profile and do not change Apple Contacts.</p> : null}
          {editing?<div className="contact-save-bar" role="region" aria-label="Save changes">
            {confirmingDiscard?<><span>Discard unsaved changes?</span><div><button ref={keepEditingRef} type="button" className="btn" onClick={cancelDiscardConfirm}>Keep Editing</button><button type="button" className="btn btn-danger" disabled={busy} onClick={discardAndProceed}>Discard</button></div></>:<>
            <div className="contact-save-bar-text"><span>{unsaved?"Unsaved changes":"Editing"}</span>{saveError?<span className="contacts-error" role="alert">{saveError}</span>:null}</div>
            <div>{unsaved?<button type="button" className="btn" disabled={busy} onClick={discard}>Discard</button>:<button type="button" className="btn" disabled={busy} onClick={exitEdit}>Done</button>}<button type="button" className="btn btn-primary" title={`Save Contact (${formatShortcut("Mod+Enter")})`} aria-keyshortcuts="Meta+Enter Control+Enter" disabled={busy||!unsaved} onClick={()=>void save()}><Check size={ICON_SIZE.md}/>Save Contact</button></div></>}
          </div>:null}
          </div>
          </div></div>
          {showRail?<SidePanelControls panel={sidePanel} label="Contact context" controlsId={CONTACTS_SIDE_PANEL_ID}/>:null}
          {showRail?<aside id={CONTACTS_SIDE_PANEL_ID} hidden={sidePanel.collapsed} className="contact-context-rail" aria-label="Contact context">
            {commitmentCard}
            {aiEnabled?<ContactEnrichmentCard contactId={selectedId} ready={aiReady} onOpenSettings={onOpenAiSettings} suggestions={visibleSuggestions} notice={enrichNotice} enriching={enriching} emailsReviewed={emailsReviewed} moreAvailable={moreEmailsAvailable} onEnrich={searchMore=>void enrich(searchMore)} onApply={applySuggestion} onOpenThread={onOpenThread}/>:null}
            {profile?<NoteBacklinkSection rows={noteMentions.rows} error={noteMentions.error} onOpenNote={onOpenNote}/>:null}
            {profile?<ContactFilesSection key={`${profile.id}:${profileRevision}`} contactId={profile.id} onShowMessage={threadId=>onOpenThread(threadId)}/>:null}
            {timeline.length?<RecentEmailsSection items={timeline} limit={CONTACT_RECENT_EMAIL_ROWS} onOpenThread={onOpenThread} onLoadOlder={timelineHasMore?()=>void loadOlder():undefined}/>:null}
          </aside>:null}
        </div>:<div className="contacts-empty-state"><ContactRound size={ICON_SIZE.display}/><p>{profiles.length===0&&!needle?"No contacts yet. Add a contact to get started.":"Select a contact to see their details"}</p></div>}
      </section>
    </div>
    {creating?<NewContactModal onClose={()=>setCreating(false)} onCreated={onNewContactCreated}/>:null}
    {groupPicker?<ContactGroupPicker title={groupPicker.source==="bulk"?`Add ${groupPicker.contactIds.length} ${groupPicker.contactIds.length===1?"contact":"contacts"} to a group`:"Add to a group"} groups={groups} currentIds={groups.filter(group=>groupPicker.contactIds.every(id=>group.memberIds.includes(id))).map(group=>group.id)} onPick={groupId=>pickGroup(groupId)} onCreate={name=>pickGroup(null,name)} onClose={()=>setGroupPicker(null)}/>:null}
  </section>;
}

/** New Contact is a modal form; the saved contact opens in read mode. */
function NewContactModal({onClose,onCreated}:{onClose():void;onCreated(saved:ContactProfile):void}){
  const [draft,setDraftState]=useState<SaveContactRequest>(empty());
  const draftRefLocal=useRef(draft);
  const [busy,setBusy]=useState(false);
  const [error,setError]=useState<string|null>(null);
  const nameRef=useRef<HTMLInputElement>(null);
  const update=(field:keyof SaveContactRequest,value:unknown)=>setDraftState(current=>{const next={...current,[field]:value};draftRefLocal.current=next;return next;});
  const submit=async(event?:React.FormEvent)=>{
    event?.preventDefault();
    if(busy)return;
    const current=draftRefLocal.current;
    setBusy(true);setError(null);
    try{
      const saved=await mailClient.saveContactProfile({...current,addresses:current.addresses.map(value=>value.trim()).filter(Boolean),links:[],phone:current.phone?.trim()||null,birthday:null});
      onCreated(saved);
    }catch(reason){setError(errorMessage(reason));setBusy(false);}
  };
  return <Modal title="New Contact" onClose={onClose} dismissible={!busy} initialFocusRef={nameRef}>
    <form className="modal-form" onSubmit={event=>void submit(event)} onKeyDown={submitOnModEnter}>
      <label><span>Name</span><input ref={nameRef} value={draft.displayName??""} disabled={busy} onChange={event=>update("displayName",event.target.value)}/></label>
      <ContactAddressField addresses={draft.addresses} disabled={busy} onChange={addresses=>update("addresses",addresses)}/>
      <label><span>Role</span><input value={draft.role??""} disabled={busy} onChange={event=>update("role",event.target.value)}/></label>
      <label><span>Company</span><input value={draft.company??""} disabled={busy} onChange={event=>update("company",event.target.value)}/></label>
      <label><span>Phone</span><input type="tel" value={draft.phone??""} disabled={busy} onChange={event=>update("phone",event.target.value)}/></label>
      {error?<p className="contacts-error" role="alert">{error}</p>:null}
      <div className="modal-form-actions"><button type="button" className="btn" disabled={busy} onClick={onClose}>Cancel</button><button type="submit" className="btn btn-primary" disabled={busy}>{busy?"Saving…":"Save Contact"}</button></div>
    </form>
  </Modal>;
}

function ContactListItem({item,selected,itemRef,onSelect,onEnter,detail,showDue=true,checked,onToggleChecked}:{item:ContactProfile;selected:boolean;itemRef?:{current:HTMLButtonElement|null};onSelect():void;onEnter?():void;detail?:string;showDue?:boolean;checked?:boolean;onToggleChecked?():void}){
  const avatar=photoUrl(item.photoData);const name=item.displayName||item.addresses[0];
  const due=showDue&&isKeepInTouchDue(item);
  const content=<><span className="contact-avatar small">{avatar?<img src={avatar} alt=""/>:<span>{(item.displayName||item.addresses[0]||"?").slice(0,1).toLocaleUpperCase()}</span>}</span><span className="contact-list-copy"><strong>{name}</strong><small>{detail??(item.company||item.addresses[0])}</small></span>{due?<CircleAlert className="contact-kit-due" size={ICON_SIZE.sm} aria-label="Due to reconnect"/>:null}{item.favorite?<Heart size={ICON_SIZE.sm} fill="currentColor"/>:null}</>;
  // In selection mode a row is a checkbox, so one click never both selects
  // the row for a bulk change and opens the profile.
  if(checked!==undefined)return <label className={`contact-list-item selectable${checked?" checked":""}`}><input type="checkbox" checked={checked} aria-label={`Select ${name}`} onChange={()=>onToggleChecked?.()}/>{content}</label>;
  // Enter on a row selects it and enters edit mode, like the Notes list;
  // other keys keep native button activation.
  return <button ref={itemRef} type="button" data-mailbox-tab-shortcut className={`contact-list-item${selected?" selected":""}`} aria-pressed={selected} onClick={onSelect} onKeyDown={event=>{if(event.key!=="Enter"||event.metaKey||event.ctrlKey||event.altKey||event.shiftKey)return;event.preventDefault();onEnter?.();}}>{content}</button>;
}

// Starts at two lines and grows with its content, so an empty About or Notes
// field takes a single row instead of a tall blank box.
function GrowingTextarea(props:TextareaHTMLAttributes<HTMLTextAreaElement>){
  const ref=useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(()=>{const element=ref.current;if(!element)return;element.style.height="auto";element.style.height=`${element.scrollHeight+element.offsetHeight-element.clientHeight}px`;},[props.value]);
  return <textarea ref={ref} rows={2} {...props}/>;
}

/**
 * AI profile suggestions, laid out like the Brief card in the email context
 * panel. "Use suggestion" only fills the edit-mode draft; nothing is
 * written until the user saves.
 */
function ContactEnrichmentCard({contactId,ready,onOpenSettings,suggestions,notice,enriching,emailsReviewed,moreAvailable,onEnrich,onApply,onOpenThread}:{contactId:string|null;ready:boolean;onOpenSettings?():void;suggestions:ContactFieldSuggestion[];notice:{text:string;failed:boolean}|null;enriching:boolean;emailsReviewed:number;moreAvailable:boolean;onEnrich(searchMore:boolean):void;onApply(item:ContactFieldSuggestion):void;onOpenThread(id:string):void}){
  const headingId=useId();
  return <section className="context-section contact-enrichment" aria-labelledby={headingId}>
    <ContextSectionHeader title="Profile Suggestions" titleId={headingId} icon={<ContactRound size={ICON_SIZE.md} />} actions={ready?<button type="button" className="btn btn-sm thread-assist-run" disabled={enriching} onClick={()=>onEnrich(false)}>{enriching?<LoaderCircle className="spin" size={ICON_SIZE.xs}/>:<Sparkles size={ICON_SIZE.xs}/>}Enhance With AI</button>:null}/>
    {!ready?<><p className="context-status">Set up an AI provider and API key in AI settings to fill empty fields from your emails.</p>{onOpenSettings?<button type="button" className="btn-link context-link-button" onClick={onOpenSettings}>AI Settings</button>:null}</>:enriching?<p className="context-status">Reading emails…</p>:!notice&&!suggestions.length&&emailsReviewed===0?<p className="context-status">Fill empty fields from your emails with this person. Nothing changes until you use a suggestion.</p>:null}
    <AiCancelButton owner={contactId} command="ai_enrich_contact" />
    {notice?<p className={notice.failed?"context-status contacts-error":"context-status"} role={notice.failed?"alert":"status"}>{notice.text}</p>:null}
    {suggestions.map((item,index)=><article key={`${item.field}-${index}`} className="contact-suggestion">
      <span className="contact-suggestion-field">{CONTACT_SUGGESTION_FIELD_LABELS[item.field]}</span>
      <strong>{item.value}</strong>
      {suggestionHasDistinctEvidence(item)?<div className="contact-suggestion-evidence"><span>From the email</span><blockquote>{item.excerpt}</blockquote></div>:null}
      <div className="contact-suggestion-actions"><button type="button" className="btn btn-sm" onClick={()=>onApply(item)}>Use suggestion</button><button type="button" className="btn-link context-link-button" onClick={()=>onOpenThread(item.sourceThreadId)}>View source email</button></div>
    </article>)}
    {emailsReviewed>0?<p className="context-section-note">{emailsReviewed} {emailsReviewed===1?"email":"emails"} reviewed</p>:null}
    {moreAvailable?<button type="button" className="btn-link context-link-button" disabled={enriching} onClick={()=>onEnrich(true)}>Search more emails</button>:null}
  </section>;
}
