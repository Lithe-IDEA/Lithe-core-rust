package lithe

// GeneratorOptionRequest is the input to an API-33 optionSource function.
// Metadata is the service's public JSON object. The call has no workspace.
type GeneratorOptionRequest struct {
	Metadata map[string]any `json:"metadata"`
}

// GeneratorOption names one selector value or a grouped item.
type GeneratorOption struct {
	Value       string `json:"value"`
	Title       string `json:"title"`
	Group       string `json:"group,omitempty"`
	Description string `json:"description,omitempty"`
}

// GeneratorOptions lists versions and items in display order. AvailableFor
// restricts item IDs to selector IDs. Omit an entry for unrestricted items.
type GeneratorOptions struct {
	Default      string              `json:"default"`
	Selectors    []GeneratorOption   `json:"selectors"`
	Items        []GeneratorOption   `json:"items"`
	AvailableFor map[string][]string `json:"availableFor,omitempty"`
}
