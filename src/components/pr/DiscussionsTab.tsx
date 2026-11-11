import { ConversationView, type ConversationState } from "../conversation/ConversationPanel";

/**
 * The Discussions tab: review summaries and top-level comments (bots marked, the CodeRabbit
 * walkthrough collapsed, "Hide bots"). The description lives on the Overview tab.
 */
export function DiscussionsTab({ loaded }: { loaded: ConversationState }) {
  return <ConversationView loaded={loaded} showDescription={false} />;
}
