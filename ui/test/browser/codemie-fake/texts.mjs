// What the people and the assistants of the invented harbour say.

/** Turns of a usual day: what is asked, and what is answered. */
export const TALK = [
  ['When is high water tomorrow?', 'High water is at **06:12** (4.8 m) and at **18:39** (4.6 m). The evening one is a little lower because the wind turns to the north – plan the *Corvina* for the morning.'],
  ['Who is on duty tonight?', 'Tonight it is **Tomas** until 02:00, then **Ines**. The phone of the tower is with whoever has the shift.'],
  ['Can you shorten this notice for me?', 'Sure:\n\n> The east pier is closed on Thursday from 08:00 to 14:00. Please use the west pier.\n\nThat is 17 words instead of 64. Shall I add why?'],
  ['Which lamps are due this week?', 'Three of them:\n\n1. Lamp 4, east pier – it flickers since Monday\n2. Lamp 9, breakwater – yearly change\n3. Lamp 11, slipway – only cleaning\n\nLamp 4 first: it is the one that ships see from outside.'],
  ['What did the night shift write down?', 'Two entries: a sail boat came in at 23:40 without lights, and the pump in shed 2 ran for 50 minutes (usual: 20). I would have somebody look at the pump today.'],
  ['Make a table of the berths, please', '| Berth | Ship | Until |\n|---|---|---|\n| 1 | *Corvina* | Thursday |\n| 2 | free | – |\n| 3 | *Marigold* | Friday, 16:00 |\n| 4 | *Old Tern* | in repair |\n\nBerth 2 is free all week.'],
  ['How do I read the depth from the script?', 'It prints one number in metres:\n\n```sh\n./depth.sh --berth 2\n# 7.4\n```\n\nBelow **6.5** it ends with code 1, so you can use it in a check.'],
  ['Is the ferry late again?', 'Yes, 12 minutes: there is fog at the outer buoy. The next one leaves on time, as far as anybody can say now.'],
  ['Thanks! Anything else for the briefing?', 'One thing: the **spring tide** on Saturday. Water will stand 40 cm higher than usual, so the boxes on the low quay have to move by Friday evening.'],
  ['Write that to the crew in a friendly way', 'Dear all,\n\nSaturday brings a spring tide – 40 cm more than usual. Could you move the boxes from the low quay by Friday evening? Coffee is on me.\n\nThank you!'],
];

/** What was asked in CodeMie's web window: with an empty line, a name after an @, and signs that mean something in HTML. */
export const WEB_TALK = [
  ['Two ladders are loose at the north quay.\n\nWho repairs them?', 'The yard does. I would close the steps until then.'],
  ['@Berth Clerk is berth 2 free, and is 6.5 < depth & depth < 8 there?', 'Berth 2 is free, and it is 7.4 m deep.'],
];

/** The answer to a message that sets nothing off. */
export const chatter = (n) => TALK[n % TALK.length][1];

/** Names of chats. */
export const TOPICS = [
  'Notice about the east pier', 'Lamp 4 flickers', 'Berths for next week', 'Minutes of the Monday round', 'Spring tide on Saturday',
  'Ferry in the fog', 'Pump in shed 2', 'New ladder for the slipway', 'Letter to the sailing club', 'Crane inspection',
  'Who has the keys?', 'Report for the port council', 'Buoy 7 has moved', 'Training for the radio', 'Paint for the breakwater',
];

export const FOLDERS = ['Briefings', 'Lamps & lenses', 'Berth plans', 'Letters'];

const CODE = `\`\`\`js
// Joins the parts of a report. "}{" inside a text is no border between two objects.
export function join(parts) {
  const text = parts.map((part) => JSON.stringify(part)).join('');
  if (!text.includes('}{')) return text;
  return text.replaceAll('}{', '}\\n{');
}
\`\`\``;

const SHELL = `\`\`\`sh
for berth in 1 2 3 4; do
  ./depth.sh --berth "$berth" || echo "Berth $berth is too shallow"
done
\`\`\``;

/** 50 KB, as a report on the weeks of a winter. */
export function longText(size = 50_000) {
  let text = '# Winter at the harbour\n\nThis is the whole report: what the water did, what broke, and what we learned – week by week.\n';
  for (let week = 1; Buffer.byteLength(text) < size; week++) {
    const days = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'].map((day, i) => (
      `| ${day} | 0${(week + i) % 6}:${10 + ((week * 7 + i * 11) % 50)} | ${(4 + ((week + i) % 9) / 10).toFixed(1)} m | ${(0.7 + ((week * i) % 6) / 10).toFixed(1)} m |`
    ));
    text += `\n## Week ${week}\n\n${TALK[week % TALK.length][1]}\n
| Day | High water | Height | Low |\n|---|---|---|---|\n${days.join('\n')}\n
- **East pier:** lamp ${week % 12 + 1} was checked, the glass is clean
- **Low quay:** water stood ${week * 7 % 40} cm above the usual mark
  - the boxes were moved in time
  - one rope was replaced
- **Shed 2:** the pump ran for ${20 + week * 3 % 30} minutes a night
\n${week % 2 ? CODE : SHELL}\n
1. Ask the night shift for the numbers before 07:00.\n2. Put them into the table; don’t round them.\n3. Tell the pilots when a berth has less than 6.5 m.\n`;
  }
  return text;
}
