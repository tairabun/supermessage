import type { ConversationSummary_Serialize as ConversationSummary, MessageView_Serialize as MessageView } from "../../bindings";

/** Test data shaped like message-store's views. */
export const alex = { participant: 1, address: "+15555550101", name: "Alex Kim" };

export const summary = (id: number, extra: Partial<ConversationSummary> = {}): ConversationSummary => ({
  id,
  key: `dm:${id}`,
  title: `Conversation ${id}`,
  members: [alex],
  is_group: false,
  services: ["IMessage"],
  last_message_at: 1000,
  preview: `preview ${id}`,
  pinned: false,
  unread: false,
  ...extra,
});

export const message = (id: number, extra: Partial<MessageView> = {}): MessageView => ({
  id,
  guid: `guid-${id}`,
  conversation: 1,
  from_me: false,
  sender: alex,
  service: "IMessage",
  sent_at: 1000 + id,
  delivered_at: null,
  read_at: null,
  edited_at: null,
  state: "Visible",
  body: `message ${id}`,
  event: null,
  reply_to: null,
  replies: 0,
  reactions: [],
  attachments: [],
  links: [],
  mentions: [],
  ...extra,
});
