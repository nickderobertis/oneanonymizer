# oneanonymizer contract

The SDK types are the source of these schemas. `oneanonymizer schema` emits them;
the core e2e suite compares that output, the SDK and the generated block below.

Workflow schema 1 is a flat graph. Steps without `needs` run in parallel on the
original input. Dependencies, including transitive dependencies, mask their findings
with one `*` per Unicode code point before the dependent reads the text. Every
step's findings survive in the union after its policy and reviewed ignores.
Known real values always run on the original input, immune to policy and ignores.

Offsets count Unicode code points, per source. Each JSON string leaf is its own
JSON pointer source. Diff inputs use the changed path and added line number.
Text output reports path, line, column, label, plugin and quoted value, followed
by a summary; JSON output is findings as JSON lines followed by a summary object.
`--emit values` emits each distinct value once. Exits: 0 clean, 1 findings, 2 error.

Plugins use `oneanonymizer-plugin.toml`, with one uv environment per name and
version under `<data dir>/plugins/<name>/<version>/`. They are discovered under
`plugins.paths`, then under `share/oneanonymizer/plugins` of the installed prefix,
where a configured plugin of the same name replaces a shipped one. Each workflow step starts
one process, handshakes protocol 1, sends detect requests, then shuts down.
Proxy variables point at a closed port during scans, proven on Linux, macOS and
Windows. The subprocess boundary is not an operating system network sandbox. The
manifest, workflow and protocol are
versioned contracts: incompatible changes require a new accepted version.

See the annotated [workflow](workflow.yaml), [ignore file](.oneanonymizer-ignore.yaml),
[replacement map](replacement-map.json), [plugin manifest](oneanonymizer-plugin.toml)
and [layered settings](oneanonymizer.yaml). All examples use synthetic values.

<!-- generated schemas -->
```json
{
  "workflow": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "Workflow",
    "type": "object",
    "properties": {
      "schema_version": {
        "type": "integer",
        "format": "uint32",
        "minimum": 0
      },
      "steps": {
        "type": "object",
        "additionalProperties": {
          "$ref": "#/$defs/Step"
        }
      },
      "replace": {
        "description": "How `replace` rewrites each label's findings; a label with no rule is reported.",
        "type": "object",
        "additionalProperties": {
          "$ref": "#/$defs/ReplaceRule"
        }
      }
    },
    "additionalProperties": false,
    "required": [
      "schema_version",
      "steps"
    ],
    "$defs": {
      "Step": {
        "type": "object",
        "properties": {
          "uses": {
            "type": "string"
          },
          "with": {
            "type": "object",
            "additionalProperties": true
          },
          "needs": {
            "type": "array",
            "items": {
              "type": "string"
            }
          },
          "policy": {
            "$ref": "#/$defs/Policy",
            "default": {}
          }
        },
        "additionalProperties": false,
        "required": [
          "uses"
        ]
      },
      "Policy": {
        "type": "object",
        "properties": {
          "min_score": {
            "type": [
              "number",
              "null"
            ],
            "format": "double"
          },
          "labels": {
            "type": "array",
            "items": {
              "type": "string"
            }
          },
          "drop_labels": {
            "type": "array",
            "items": {
              "type": "string"
            }
          }
        },
        "additionalProperties": false
      },
      "ReplaceRule": {
        "description": "One label's replacement, chosen by `with`.",
        "oneOf": [
          {
            "description": "A fake full name; a first or last name alone gets the matching part.",
            "type": "object",
            "properties": {
              "with": {
                "type": "string",
                "const": "name"
              }
            },
            "required": [
              "with"
            ],
            "additionalProperties": false
          },
          {
            "description": "Another real date, written as the original is.",
            "type": "object",
            "properties": {
              "with": {
                "type": "string",
                "const": "date"
              }
            },
            "required": [
              "with"
            ],
            "additionalProperties": false
          },
          {
            "description": "A number that cannot be dialled, in the original's punctuation or spoken digits.",
            "type": "object",
            "properties": {
              "with": {
                "type": "string",
                "const": "phone"
              }
            },
            "required": [
              "with"
            ],
            "additionalProperties": false
          },
          {
            "description": "An address at a reserved domain.",
            "type": "object",
            "properties": {
              "with": {
                "type": "string",
                "const": "email"
              }
            },
            "required": [
              "with"
            ],
            "additionalProperties": false
          },
          {
            "description": "Random text matching `generate`; with `match`, only its `value` group is replaced.",
            "type": "object",
            "properties": {
              "with": {
                "type": "string",
                "const": "pattern"
              },
              "match": {
                "type": [
                  "string",
                  "null"
                ]
              },
              "generate": {
                "type": "string"
              }
            },
            "additionalProperties": false,
            "required": [
              "with",
              "generate"
            ]
          },
          {
            "description": "This fixed text.",
            "type": "object",
            "properties": {
              "with": {
                "type": "string",
                "const": "token"
              },
              "token": {
                "type": "string"
              }
            },
            "additionalProperties": false,
            "required": [
              "with",
              "token"
            ]
          },
          {
            "description": "The field emptied, or the text deleted.",
            "type": "object",
            "properties": {
              "with": {
                "type": "string",
                "const": "remove"
              }
            },
            "required": [
              "with"
            ],
            "additionalProperties": false
          },
          {
            "description": "Left as it is and no finding, unless it is a known real value.",
            "type": "object",
            "properties": {
              "with": {
                "type": "string",
                "const": "keep"
              }
            },
            "required": [
              "with"
            ],
            "additionalProperties": false
          }
        ]
      }
    }
  },
  "ignore_file": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "IgnoreFile",
    "type": "object",
    "properties": {
      "schema_version": {
        "type": "integer",
        "format": "uint32",
        "minimum": 0
      },
      "ignores": {
        "type": "array",
        "items": {
          "$ref": "#/$defs/Ignore"
        }
      }
    },
    "additionalProperties": false,
    "required": [
      "schema_version",
      "ignores"
    ],
    "$defs": {
      "Ignore": {
        "type": "object",
        "properties": {
          "labels": {
            "type": "array",
            "items": {
              "type": "string"
            }
          },
          "plugins": {
            "type": "array",
            "items": {
              "type": "string"
            }
          },
          "paths": {
            "type": "array",
            "items": {
              "type": "string"
            }
          },
          "reason": {
            "type": "string"
          },
          "value": {
            "type": "string"
          },
          "pattern": {
            "type": "string"
          }
        },
        "required": [
          "reason"
        ],
        "oneOf": [
          {
            "type": "object",
            "properties": {
              "value": {
                "type": "string"
              }
            },
            "required": [
              "value"
            ]
          },
          {
            "type": "object",
            "properties": {
              "pattern": {
                "type": "string"
              }
            },
            "required": [
              "pattern"
            ]
          }
        ],
        "additionalProperties": false
      }
    }
  },
  "replacement_map": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "Map_of_string",
    "type": "object",
    "additionalProperties": {
      "type": "string"
    }
  },
  "plugin_manifest": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "PluginManifest",
    "type": "object",
    "properties": {
      "name": {
        "type": "string"
      },
      "version": {
        "type": "string"
      },
      "protocols": {
        "type": "array",
        "items": {
          "type": "integer",
          "format": "uint32",
          "minimum": 0
        }
      },
      "labels": {
        "type": "array",
        "items": {
          "type": "string"
        }
      },
      "command": {
        "type": "array",
        "items": {
          "type": "string"
        }
      },
      "install": {
        "$ref": "#/$defs/Install"
      }
    },
    "additionalProperties": false,
    "required": [
      "name",
      "version",
      "protocols",
      "labels",
      "command",
      "install"
    ],
    "$defs": {
      "Install": {
        "type": "object",
        "properties": {
          "python": {
            "type": "string"
          },
          "requirements": {
            "type": "array",
            "items": {
              "type": "string"
            }
          },
          "index_urls": {
            "type": "array",
            "items": {
              "type": "string"
            },
            "default": []
          },
          "post_install": {
            "type": "array",
            "items": {
              "type": "array",
              "items": {
                "type": "string"
              }
            },
            "default": []
          }
        },
        "additionalProperties": false,
        "required": [
          "python",
          "requirements"
        ]
      }
    }
  },
  "plugin_protocol": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "PluginProtocol",
    "type": "object",
    "properties": {
      "request": {
        "$ref": "#/$defs/PluginRequest"
      },
      "response": {
        "$ref": "#/$defs/PluginResponse"
      }
    },
    "required": [
      "request",
      "response"
    ],
    "$defs": {
      "PluginRequest": {
        "oneOf": [
          {
            "type": "object",
            "properties": {
              "op": {
                "type": "string",
                "const": "hello"
              },
              "protocols": {
                "type": "array",
                "items": {
                  "type": "integer",
                  "format": "uint32",
                  "minimum": 0
                }
              }
            },
            "additionalProperties": false,
            "required": [
              "op",
              "protocols"
            ]
          },
          {
            "type": "object",
            "properties": {
              "op": {
                "type": "string",
                "const": "detect"
              },
              "protocol": {
                "type": "integer",
                "format": "uint32",
                "minimum": 0
              },
              "id": {
                "type": "string"
              },
              "text": {
                "type": "string"
              },
              "settings": {
                "type": "object",
                "additionalProperties": true
              }
            },
            "additionalProperties": false,
            "required": [
              "op",
              "protocol",
              "id",
              "text",
              "settings"
            ]
          },
          {
            "type": "object",
            "properties": {
              "op": {
                "type": "string",
                "const": "shutdown"
              }
            },
            "required": [
              "op"
            ],
            "additionalProperties": false
          }
        ]
      },
      "PluginResponse": {
        "anyOf": [
          {
            "$ref": "#/$defs/HelloResponse"
          },
          {
            "$ref": "#/$defs/DetectResponse"
          }
        ]
      },
      "HelloResponse": {
        "type": "object",
        "properties": {
          "protocol": {
            "type": "integer",
            "format": "uint32",
            "minimum": 0
          },
          "name": {
            "type": "string"
          },
          "version": {
            "type": "string"
          },
          "labels": {
            "type": "array",
            "items": {
              "type": "string"
            }
          }
        },
        "additionalProperties": false,
        "required": [
          "protocol",
          "name",
          "version",
          "labels"
        ]
      },
      "DetectResponse": {
        "type": "object",
        "properties": {
          "id": {
            "type": "string"
          },
          "findings": {
            "type": "array",
            "items": {
              "$ref": "#/$defs/SpanFinding"
            }
          }
        },
        "additionalProperties": false,
        "required": [
          "id",
          "findings"
        ]
      },
      "SpanFinding": {
        "type": "object",
        "properties": {
          "start": {
            "type": "integer",
            "format": "uint",
            "minimum": 0
          },
          "end": {
            "type": "integer",
            "format": "uint",
            "minimum": 0
          },
          "label": {
            "type": "string"
          },
          "score": {
            "type": "number",
            "format": "double"
          },
          "replacement": {
            "description": "The text to write in place of this finding, used before its label's rule.",
            "type": [
              "string",
              "null"
            ]
          }
        },
        "additionalProperties": false,
        "required": [
          "start",
          "end",
          "label",
          "score"
        ]
      }
    }
  },
  "finding": {
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "title": "Finding",
    "type": "object",
    "properties": {
      "source": {
        "type": "string"
      },
      "start": {
        "type": "integer",
        "format": "uint",
        "minimum": 0
      },
      "end": {
        "type": "integer",
        "format": "uint",
        "minimum": 0
      },
      "label": {
        "type": "string"
      },
      "plugin": {
        "type": "string"
      },
      "score": {
        "type": "number",
        "format": "double"
      },
      "value": {
        "type": "string"
      },
      "line": {
        "type": [
          "integer",
          "null"
        ],
        "format": "uint",
        "minimum": 0
      }
    },
    "additionalProperties": false,
    "required": [
      "source",
      "start",
      "end",
      "label",
      "plugin",
      "score",
      "value"
    ]
  }
}
```
<!-- end schemas -->
