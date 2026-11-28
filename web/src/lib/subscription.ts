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
};
