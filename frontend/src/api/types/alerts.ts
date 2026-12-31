export interface AlertRuleDto {
  id: string;
  name: string;
  eventType: string;
  channel: string;
  threshold: number | null;
  cooldownMinutes: number;
  enabled: boolean;
  createdAt: string;
}

export interface AlertRuleCreateDto {
  name: string;
  eventType: string;
  channel: string;
  threshold?: number;
  cooldownMinutes?: number;
}

export interface AlertNotificationDto {
  id: number;
  eventType: string;
  channel: string;
  message: string;
  delivered: boolean;
  error: string | null;
  createdAt: string;
  attempts: number;
  /** Set while delivery is still being tried */
  nextAttemptAt: string | null;
  deliveredAt: string | null;
  /** Page with the alert's details; null for alerts from before links were kept */
  link: string | null;
}
