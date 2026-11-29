export type SubscriptionCredits = {
  hasCredits: boolean;
  unlimited: boolean;
  balance?: number | null;
  used?: number | null;
  limit?: number | null;
  unit?: string | null;
};

export type Subscription = {
  profileId: string;
  profileName: string;
  provider: string;
  planType: string | null;
  status: string;
  observedAt: string | null;
  error: string | null;
  windows: {
    id: string;
    label: string;
    usedPercent: number;
    windowDurationMins: number | null;
    resetsAt: string | null;
  }[];
  credits?: SubscriptionCredits | null;
};
