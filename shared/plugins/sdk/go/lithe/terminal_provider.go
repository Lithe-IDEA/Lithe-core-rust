package lithe

// TerminalProviderPermission grants no backend terminal methods.
const TerminalProviderPermission = "terminal.provide"

// TerminalProvider is one manifest ui.terminalProviders entry.
type TerminalProvider struct {
	ID         string             `json:"id"`
	Title      string             `json:"title"`
	NativeView TerminalNativeView `json:"nativeView"`
	Variants   []TerminalVariant  `json:"variants"`
}

// ActivationEvent returns the required on-demand activation event.
func (p TerminalProvider) ActivationEvent() string { return "onTerminalProvider:" + p.ID }

// TerminalNativeView pins the package library without granting load consent.
type TerminalNativeView struct {
	Library    string `json:"library"`
	SHA256     string `json:"sha256"`
	MaxPending *int   `json:"maxPending,omitempty"`
}

// TerminalVariant is one indivisible row. Use []string{} for no features.
type TerminalVariant struct {
	ID        string   `json:"id"`
	Session   string   `json:"session"`
	Surface   string   `json:"surface"`
	Authority []string `json:"authority"`
	Features  []string `json:"features"`
}
