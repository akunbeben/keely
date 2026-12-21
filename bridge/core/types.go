// Package core holds Keely's decisions: what a message becomes in a chat, whose chat it is, what
// a reply carries, what may happen to a scheduled message. It is pure. Everything it needs comes
// in as arguments, WhatsApp's data included, already translated; everything it decides goes out
// as values, for the bridge around it to store, send and show. It never reads a clock, a
// database, a file or a socket, and knows nothing of whatsmeow (see TestCoreIsPure).
package core

// Message status. Incoming messages use StatusUnread or StatusRead.
const (
	StatusFailed    = -1
	StatusPending   = 0
	StatusUnread    = 0
	StatusSent      = 1
	StatusDelivered = 2
	StatusRead      = 3
)

// Message kinds. Plain text has none.
const (
	KindImage    = "image"
	KindSticker  = "sticker"
	KindRevoked  = "revoked"
	KindVideo    = "video"
	KindDocument = "document"
	KindAudio    = "audio" // a voice message or audio file; its Text is "[Voice message]"
	// A call in a chat's history. Text says what kind of call it was ("Missed voice call");
	// Caption, how it went (its length, or "No answer"). Empty Caption on an incoming call means
	// it was missed.
	KindCall = "call"
)

type Msg struct {
	ID     string `json:"id"`
	FromMe bool   `json:"from_me"`
	TS     int64  `json:"ts"`
	Text   string `json:"text"`
	Status int    `json:"status"`
	Kind   string `json:"kind,omitempty"`
	W      int    `json:"w,omitempty"`
	H      int    `json:"h,omitempty"`
	File   string `json:"file,omitempty"`  // the downloaded media
	Thumb  string `json:"thumb,omitempty"` // a small preview, until File arrives
	Edited bool   `json:"edited,omitempty"`
	// A document's caption; its Text is the file name.
	Caption string `json:"caption,omitempty"`
	// File size in bytes, for videos and documents.
	Size int64 `json:"size,omitempty"`
	// The message this one replies to.
	QuoteID     string `json:"quote_id,omitempty"`
	QuoteText   string `json:"quote_text,omitempty"`
	QuoteFromMe bool   `json:"quote_from_me,omitempty"`
	Forwarded   bool   `json:"forwarded,omitempty"`
	QuoteName   string `json:"quote_name,omitempty"`
	// Who sent an incoming group message.
	Sender     string `json:"sender,omitempty"`
	SenderName string `json:"sender_name,omitempty"`
	// Names tagged in the text, each shown there as "@Name".
	Mentions []string `json:"mentions,omitempty"`
	// The JIDs tagged, as WhatsApp sent them: a phone number or a LID.
	MentionJIDs []string `json:"-"`
	// The emoji under it, counted.
	Reactions []Reaction `json:"reactions,omitempty"`
	// The link preview a text carries: the link as typed, and its page's title and
	// description. Thumb is its picture.
	Link      string `json:"link,omitempty"`
	LinkTitle string `json:"link_title,omitempty"`
	LinkText  string `json:"link_text,omitempty"`

	Media   []byte `json:"-"` // the media's details as WhatsApp gave them, to download it later
	Preview []byte `json:"-"` // the small picture WhatsApp embeds in the message
}

// Empty reports a message that shows nothing in a chat.
func (m Msg) Empty() bool { return m.Kind == "" && m.Text == "" }

type Chat struct {
	JID        string `json:"jid"`
	Name       string `json:"name"`
	LastTS     int64  `json:"last_ts"`
	LastText   string `json:"last_text"`
	LastKind   string `json:"last_kind"`
	LastFromMe bool   `json:"last_from_me"`
	LastStatus int    `json:"last_status"`
	LastSender string `json:"last_sender"`
	Unread     int    `json:"unread"`
	Pinned     bool   `json:"pinned"`
	Archived   bool   `json:"archived"`
	// Marked unread by hand, with no unread message.
	MarkedUnread bool `json:"marked_unread"`
	// Someone wrote last and seems to wait for an answer (see NeedsReply).
	NeedsReply bool `json:"needs_reply,omitempty"`
	// The profile or group picture on disk, if any.
	Avatar   string `json:"avatar,omitempty"`
	AvatarID string `json:"-"`
	AvatarAt int64  `json:"-"` // when the picture was last checked
}

// Member is someone in a group, with the name a tag shows after "@".
type Member struct {
	JID  string `json:"jid"`
	Name string `json:"name"`
}
