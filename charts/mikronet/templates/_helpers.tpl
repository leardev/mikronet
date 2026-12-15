{{/* Chart name */}}
{{- define "mikronet.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/* Full name: <release>-mikronet, or the release name when it already contains the chart name */}}
{{- define "mikronet.fullname" -}}
{{- if .Values.fullnameOverride }}
{{- .Values.fullnameOverride | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- $name := default .Chart.Name .Values.nameOverride }}
{{- if contains $name .Release.Name }}
{{- .Release.Name | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" }}
{{- end }}
{{- end }}
{{- end }}

{{/* Name of one component: <fullname>-<component> */}}
{{- define "mikronet.componentName" -}}
{{- printf "%s-%s" (include "mikronet.fullname" .root) .component | trunc 63 | trimSuffix "-" }}
{{- end }}

{{- define "mikronet.chart" -}}
{{- printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/* Labels of every resource. Call with (dict "root" $ "component" "backend") */}}
{{- define "mikronet.labels" -}}
helm.sh/chart: {{ include "mikronet.chart" .root }}
{{ include "mikronet.selectorLabels" . }}
app.kubernetes.io/version: {{ .root.Chart.AppVersion | quote }}
app.kubernetes.io/managed-by: {{ .root.Release.Service }}
app.kubernetes.io/part-of: mikronet
{{- with .root.Values.commonLabels }}
{{ toYaml . }}
{{- end }}
{{- end }}

{{- define "mikronet.selectorLabels" -}}
app.kubernetes.io/name: {{ include "mikronet.name" .root }}
app.kubernetes.io/instance: {{ .root.Release.Name }}
{{- if .component }}
app.kubernetes.io/component: {{ .component }}
{{- end }}
{{- end }}

{{- define "mikronet.serviceAccountName" -}}
{{- if .Values.serviceAccount.create }}
{{- default (include "mikronet.fullname" .) .Values.serviceAccount.name }}
{{- else }}
{{- default "default" .Values.serviceAccount.name }}
{{- end }}
{{- end }}

{{/* Image reference. Call with (dict "root" $ "image" .Values.backend.image) */}}
{{- define "mikronet.image" -}}
{{- $tag := .image.tag | default .root.Chart.AppVersion | toString }}
{{- if .image.digest }}
{{- printf "%s@%s" .image.repository .image.digest }}
{{- else }}
{{- printf "%s:%s" .image.repository $tag }}
{{- end }}
{{- end }}

{{/* imagePullPolicy line, left out when empty so Kubernetes picks the default for the tag */}}
{{- define "mikronet.pullPolicy" -}}
{{- with .pullPolicy }}
imagePullPolicy: {{ . }}
{{- end }}
{{- end }}

{{/* ── Database ── */}}

{{- define "mikronet.db.host" -}}
{{- if .Values.timescaledb.enabled }}
{{- include "mikronet.componentName" (dict "root" . "component" "timescaledb") }}
{{- else }}
{{- required "externalDatabase.host is required when timescaledb.enabled is false" .Values.externalDatabase.host }}
{{- end }}
{{- end }}

{{- define "mikronet.db.port" -}}
{{- if .Values.timescaledb.enabled }}5432{{ else }}{{ .Values.externalDatabase.port }}{{ end }}
{{- end }}

{{- define "mikronet.db.database" -}}
{{- if .Values.timescaledb.enabled }}{{ .Values.timescaledb.auth.database }}{{ else }}{{ .Values.externalDatabase.database }}{{ end }}
{{- end }}

{{- define "mikronet.db.username" -}}
{{- if .Values.timescaledb.enabled }}{{ .Values.timescaledb.auth.username }}{{ else }}{{ .Values.externalDatabase.username }}{{ end }}
{{- end }}

{{/* The secret holding the database password, and its key */}}
{{- define "mikronet.db.secretName" -}}
{{- $db := ternary .Values.timescaledb.auth .Values.externalDatabase .Values.timescaledb.enabled }}
{{- default (include "mikronet.componentName" (dict "root" . "component" "db")) $db.existingSecret }}
{{- end }}

{{- define "mikronet.db.secretKey" -}}
{{- $db := ternary .Values.timescaledb.auth .Values.externalDatabase .Values.timescaledb.enabled }}
{{- if $db.existingSecret }}{{ $db.existingSecretPasswordKey }}{{ else }}password{{ end }}
{{- end }}

{{/* Whether the chart creates the database password secret */}}
{{- define "mikronet.db.createSecret" -}}
{{- $db := ternary .Values.timescaledb.auth .Values.externalDatabase .Values.timescaledb.enabled }}
{{- if not $db.existingSecret }}true{{ end }}
{{- end }}

{{/* libpq environment for psql (init containers) */}}
{{- define "mikronet.db.pgEnv" -}}
- name: PGHOST
  value: {{ include "mikronet.db.host" . | quote }}
- name: PGPORT
  value: {{ include "mikronet.db.port" . | quote }}
- name: PGDATABASE
  value: {{ include "mikronet.db.database" . | quote }}
- name: PGUSER
  value: {{ include "mikronet.db.username" . | quote }}
- name: PGPASSWORD
  valueFrom:
    secretKeyRef:
      name: {{ include "mikronet.db.secretName" . }}
      key: {{ include "mikronet.db.secretKey" . }}
{{- end }}

{{/* Secret with the backend's tokens, when it has any */}}
{{- define "mikronet.backend.tokenSecret" -}}
{{- $s := .Values.backend.secrets }}
{{- if $s.existingSecret }}
{{- $s.existingSecret }}
{{- else if or $s.ipinfoToken $s.abusechAuthKey }}
{{- include "mikronet.componentName" (dict "root" . "component" "backend") }}
{{- end }}
{{- end }}
