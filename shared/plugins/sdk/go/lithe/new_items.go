package lithe

// NewItemRequest holds the parameters of a ui.newItems function (API-03,
// API-33). Directory and SourceRoot are relative to the workspace in the call
// context. A nil source root permits inference. An empty root is explicit.
type NewItemRequest struct {
	ActionID   string  `json:"actionID"`
	Directory  string  `json:"directory"`
	SourceRoot *string `json:"sourceRoot,omitempty"`
	VariantID  string  `json:"variantID,omitempty"`
	Name       string  `json:"name"`
	Language   string  `json:"language"`
}

// NewItemFile proposes one file under the selected directory. Text is
// required, even when empty. The host owns creation and conflict handling.
type NewItemFile struct {
	Path string `json:"path"`
	Text string `json:"text"`
}

// NewItemDirectory proposes a folder relative to the selected directory.
type NewItemDirectory struct {
	Path string `json:"path"`
}

// NewItemError leaves the prompt open with a localized validation message.
type NewItemError struct {
	Error string `json:"error"`
}
