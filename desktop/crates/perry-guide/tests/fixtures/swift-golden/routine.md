```json
{
  "appBundleIDs" : [
    "com.example.app",
    "com.example.helper"
  ],
  "createdAt" : 750000000.25,
  "id" : "00000000-0000-4000-8000-000000000030",
  "name" : "Save a \"report\"",
  "parameters" : [
    {
      "kind" : "text",
      "maxLength" : 512,
      "name" : "q",
      "prompt" : "What?"
    }
  ],
  "provenance" : "tested",
  "revision" : 3,
  "schemaVersion" : 1,
  "steps" : [
    {
      "action" : {
        "click" : {

        }
      },
      "requiresHuman" : false,
      "summary" : "Click Save",
      "target" : {
        "label" : "Save",
        "role" : "button"
      }
    },
    {
      "action" : {
        "doubleClick" : {

        }
      },
      "outcome" : "opened",
      "requiresHuman" : false,
      "summary" : "Double-click it",
      "target" : {
        "label" : "Save",
        "role" : "button"
      }
    },
    {
      "action" : {
        "typeText" : {
          "_0" : {
            "literal" : {
              "_0" : "quarterly é\n"
            }
          }
        }
      },
      "requiresHuman" : false,
      "summary" : "Type",
      "target" : {
        "label" : "Search",
        "role" : "textField",
        "subrole" : "AXSearchField"
      }
    },
    {
      "action" : {
        "typeText" : {
          "_0" : {
            "parameter" : {
              "name" : "q",
              "prompt" : "What?"
            }
          }
        }
      },
      "requiresHuman" : false,
      "summary" : "Ask",
      "target" : {
        "label" : "Search",
        "role" : "textField",
        "subrole" : "AXSearchField"
      }
    },
    {
      "action" : {
        "pressKey" : {
          "_0" : "return"
        }
      },
      "requiresHuman" : false,
      "summary" : "Press return"
    },
    {
      "action" : {
        "hotkey" : {
          "key" : "s",
          "modifiers" : [
            "command",
            "shift"
          ]
        }
      },
      "requiresHuman" : false,
      "summary" : "Press Command-Shift-S"
    },
    {
      "action" : {
        "wait" : {
          "milliseconds" : 400
        }
      },
      "requiresHuman" : false,
      "summary" : "Wait"
    },
    {
      "action" : {
        "click" : {

        }
      },
      "requiresHuman" : true,
      "summary" : "Do it yourself"
    }
  ],
  "verifiedRuns" : 2
}
```

# Save a "report"

## Steps
1. Click Save
2. Double-click it
3. Type
4. Ask
5. Press return
6. Press Command-Shift-S
7. Wait
8. Do it yourself *(manual step)*
