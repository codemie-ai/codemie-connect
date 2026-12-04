// Where a meeting's Tasks section accepts its tasks to review (spec "The task target"; task
// provider design §10): `localTaskTarget` is Connect's own board, `providerTaskTarget` the active
// provider (Todoist); both add through `moveTask`. `activeTaskTarget` is the one app.js hands the
// meetings controller: the target of whichever provider is active now.
import { activeProvider } from './tasks-model.js';

/** `add(ids)`: moves each id to To do, as accepting it from review does. Never throws for one
 *  task's failure; resolves `{done, failed}` with every id sorted into one or the other. */
async function accept(moveTask, ids) {
  const done = [];
  const failed = [];
  for (const id of ids || []) {
    try {
      await moveTask(id, 'todo', { log: 'Accepted from review' });
      done.push(id);
    } catch (e) {
      failed.push({ id, message: e?.message || String(e) });
    }
  }
  return { done, failed };
}

/** A provider as a task target: the Tasks section reads "Add N to <label>". */
export function providerTaskTarget({ label, moveTask }) {
  return {
    label,
    add: ids => accept(moveTask, ids),
  };
}

/** The local Tasks board as a task target. */
export function localTaskTarget({ moveTask }) {
  return providerTaskTarget({ label: 'Tasks', moveTask });
}

/** The target of the provider active in `snap()`, made again when `taskProvider.active` (or its
 *  name) changes; its `label` is read at each draw. */
export function activeTaskTarget({ snap, moveTask }) {
  let made = null;
  const current = () => {
    const s = snap();
    const id = activeProvider(s);
    const name = s.taskProvider?.name || 'your task app';
    if (made?.id !== id || made.name !== name) {
      made = {
        id, name,
        target: id === 'local' ? localTaskTarget({ moveTask }) : providerTaskTarget({ label: name, moveTask }),
      };
    }
    return made.target;
  };
  return {
    get label() { return current().label; },
    add: ids => current().add(ids),
  };
}

/** An Inbox add's toast: `local` as before with Local, "Added to <provider>" with a provider. */
export const addedLine = (s, local) => (activeProvider(s) === 'local' ? local : `Added to ${s.taskProvider?.name || 'your task app'}`);
