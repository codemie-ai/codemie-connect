import { DEFAULT_FILTERS } from './tasks-model.js';

// Workspaces are hidden until they are redesigned, so Connect always runs in Personal.
// Backend workspace data stays; only the active selection is reset.
export async function bootWorkspace(store, snapshot) {
  if (snapshot.settings.activeWorkspace !== 'personal') {
    await store.mutate('workspace_select', { id: 'personal' });
  }
}

/**
 * Applies a tray row's open target to the window `state` and returns the route to open, or null
 * for a payload that is not one: `{route:'inbox', lane}` sets the Inbox lane (only `critical` or
 * `reply`; none leaves it as it was), `{route:'tasks', due:'today'}` sets the Tasks Due filter.
 * Either clears the page's other filters, so the list shows the set the menu bar counted.
 */
export function applyOpenTarget(state, payload) {
  if (payload?.route === 'inbox') {
    if (payload.lane === 'critical' || payload.lane === 'reply') Object.assign(state, { lane: payload.lane, selectedMessage: null, channel: 'all', search: '', showArchived: false, showSnoozed: false });
    return 'inbox';
  }
  if (payload?.route === 'tasks') {
    if (payload.due === 'today') Object.assign(state.tasks, { archive: false, filters: { ...DEFAULT_FILTERS, due: 'today' } });
    return 'tasks';
  }
  return null;
}

// A notification may only navigate into Personal while workspaces are hidden.
export function notificationWorkspaceToSelect(payload, activeWorkspace) {
  return payload.workspaceId === 'personal' && activeWorkspace !== 'personal' ? 'personal' : null;
}
