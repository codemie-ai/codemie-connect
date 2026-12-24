// GENERATED from flow-templates.json (the single source; Rust reads that file with include_str!).
// The webview's older WKWebView cannot import JSON modules, so this re-exports it. Regenerate:
//   node -e "const fs=require('fs');fs.writeFileSync('ui/workspace/flow-templates.js',fs.readFileSync('ui/workspace/flow-templates.js','utf8').split('\n').slice(0,4).join('\n')+'\nexport default '+JSON.stringify(JSON.parse(fs.readFileSync('ui/workspace/flow-templates.json','utf8')),null,2)+';\n')"
// A test fails when the two differ.
export default {
  "budget-requests": {
    "name": "Budget requests",
    "iconName": "alert",
    "description": "When a budget request arrives by mail: its fields are checked, a reply is prepared for you to approve, and the request is tracked until the budget is set.",
    "checkSet": {
      "name": "Budget request fields",
      "checks": [
        {
          "id": "code",
          "name": "Request code",
          "kind": "pattern",
          "field": "body",
          "pattern": "[A-Z][A-Z0-9]+-[A-Z0-9]+"
        },
        {
          "id": "amount",
          "name": "Amount",
          "kind": "field",
          "label": "Amount"
        },
        {
          "id": "period",
          "name": "Period",
          "kind": "field",
          "label": "Period"
        },
        {
          "id": "owner",
          "name": "Owner",
          "kind": "field",
          "label": "Owner"
        },
        {
          "id": "owner-approval",
          "name": "Owner approval",
          "kind": "custom",
          "instruction": "The mail says the owner of the budget has approved the request."
        }
      ]
    },
    "automation": {
      "name": "Budget requests",
      "category": "custom",
      "trigger": {
        "kind": "event",
        "event": "mail_from",
        "senders": [],
        "keywords": []
      },
      "meaning": {
        "description": "A request to approve or set a CodeMie budget: it asks for an amount of budget for a project, a period and an owner.",
        "examples": []
      },
      "read": {
        "triggerConversation": true
      },
      "prompt": "A budget request came in. Use the results of the checks to choose the outcome that fits: approve it and mention the operator, ask the requester for the missing details, or ask the owner to approve. Keep the reply short and name exactly what is missing.",
      "outcomes": [
        {
          "id": "outcome-1",
          "name": "Approve",
          "when": "Every required field is present and the owner has approved the request.",
          "replyInstruction": "Confirm the request and ask the operator to set the budget.",
          "sendMode": "ask_approval",
          "approvesRequest": true,
          "mention": {
            "name": "Operator",
            "email": "operator@example.com"
          },
          "moveTo": "waiting-operator"
        },
        {
          "id": "outcome-2",
          "name": "Ask for details",
          "when": "A required field is missing or does not look right.",
          "replyInstruction": "Ask the requester for the fields that are missing, by name.",
          "sendMode": "ask_approval",
          "moveTo": "waiting-requester"
        },
        {
          "id": "outcome-3",
          "name": "Ask the owner",
          "when": "The fields are complete but the owner has not approved.",
          "replyInstruction": "Ask the owner to approve the request in a reply.",
          "sendMode": "ask_approval",
          "moveTo": "waiting-requester"
        }
      ],
      "track": {
        "stages": [
          {
            "id": "needs-you",
            "label": "Needs you",
            "kind": "needs_us"
          },
          {
            "id": "waiting-operator",
            "label": "Waiting for the operator",
            "kind": "waiting"
          },
          {
            "id": "waiting-requester",
            "label": "Waiting for the requester",
            "kind": "waiting"
          },
          {
            "id": "set",
            "label": "Budget set",
            "kind": "done"
          }
        ],
        "closingPhrases": [
          "budget set"
        ],
        "critical": true
      },
      "deliver": {
        "today": true,
        "notify": true
      },
      "catchUp": false
    }
  },
  "client-support": {
    "name": "Client support channels",
    "iconName": "chat",
    "description": "Tracks the Teams channels whose name ends with support: who still owes an answer, within your working hours.",
    "automation": {
      "name": "Client support channels",
      "category": "custom",
      "trigger": {
        "kind": "event",
        "event": "channel_message",
        "senders": [],
        "keywords": [],
        "channelPatterns": [
          {
            "teams": [],
            "match": "ends_with",
            "text": "support"
          }
        ]
      },
      "read": {},
      "prompt": "",
      "track": {
        "stages": [
          {
            "id": "needs-us",
            "label": "Needs us",
            "kind": "needs_us"
          },
          {
            "id": "waiting",
            "label": "Waiting for the client",
            "kind": "waiting"
          },
          {
            "id": "done",
            "label": "Answered",
            "kind": "done"
          }
        ],
        "ourSide": [],
        "limitMins": 240,
        "workingHours": {
          "days": [
            1,
            2,
            3,
            4,
            5
          ],
          "start": "09:00",
          "end": "19:00"
        },
        "mentionsAtOnce": true
      },
      "deliver": {},
      "catchUp": false
    }
  },
  "relevant-only": {
    "name": "Relevant-only channels",
    "iconName": "activity",
    "description": "Each weekday: what in the channels you choose matters to you, in a report and on Today.",
    "automation": {
      "name": "Relevant-only channels",
      "category": "daily",
      "trigger": {
        "kind": "schedule",
        "days": [
          1,
          2,
          3,
          4,
          5
        ],
        "time": "09:00"
      },
      "read": {
        "channels": []
      },
      "relevance": {
        "description": "Messages that ask something of me, announce a decision that changes my work, or report a problem I own."
      },
      "prompt": "Summarize only the channel messages that are relevant to me, as the relevance description says. For each, give the channel, what it says in one or two sentences and what I should do. Skip everything else.",
      "deliver": {
        "report": true,
        "today": true
      },
      "catchUp": true
    }
  },
  "morning-briefing": {
    "name": "Morning briefing",
    "iconName": "coffee",
    "description": "Each weekday at 08:00: one briefing with your critical requests, client channels, replies owed, tasks due, relevant channels, group chats and FYIs.",
    "automation": {
      "name": "Morning briefing",
      "category": "daily",
      "trigger": {
        "kind": "schedule",
        "days": [
          1,
          2,
          3,
          4,
          5
        ],
        "time": "08:00"
      },
      "read": {},
      "prompt": "Summarize each group chat for the period: the main topics, decisions made, questions to me and links worth opening. Skip small talk.",
      "briefing": {
        "sections": [
          {
            "id": "s1",
            "title": "Critical",
            "source": {
              "flow": "budget-requests"
            }
          },
          {
            "id": "s2",
            "title": "Clients",
            "source": {
              "flow": "client-support"
            }
          },
          {
            "id": "s3",
            "title": "Needs reply",
            "source": {
              "read": "needsReply"
            }
          },
          {
            "id": "s4",
            "title": "Tasks due",
            "source": {
              "read": "tasksDue"
            }
          },
          {
            "id": "s5",
            "title": "Relevant",
            "source": {
              "flow": "relevant-only"
            }
          },
          {
            "id": "s6",
            "title": "Group chats",
            "source": {
              "read": "chats"
            }
          },
          {
            "id": "s7",
            "title": "FYI",
            "source": {
              "read": "fyi"
            }
          }
        ]
      },
      "deliver": {
        "report": true,
        "today": true,
        "notify": true
      },
      "catchUp": true
    }
  }
};
