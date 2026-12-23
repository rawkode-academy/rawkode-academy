<template>
	<div :class="s.root">
		<p role="status" aria-live="polite" aria-atomic="true" :class="s.hidden">{{ statusMessage }}</p>
		<p :id="errorId" role="alert" aria-atomic="true" :class="error ? s.error : s.hidden" :data-error-code="errorCode || undefined">{{ error }}</p>
		<p v-if="fallback" :class="s.copy">
			<a :href="fallbackMailto">Email me directly</a> with the details you entered.
		</p>
		<div v-if="submitted" :class="[s.panel, s.status]">
			<h3 ref="successHeading" :class="s.heading" tabindex="-1">Enquiry received</h3>
			<p :class="s.copy">I read every enquiry and will reply by email.</p>
		</div>
		<form
			v-else
			method="POST"
			action="?_action=partnership.applyForm"
			ref="formElement"
			:class="s.form"
			@submit="onSubmit"
			:aria-busy="loading"
			:aria-describedby="error ? errorId : undefined"
		>
			<fieldset :class="[s.form, 'form-controls']" :disabled="loading" aria-label="Academy enquiry" @input="trackStarted">
				<div class="form-honeypot" aria-hidden="true">
					<label :for="honeypotId">Website</label>
					<input
						:id="honeypotId"
						v-model="website"
						type="text"
						name="website"
						tabindex="-1"
						autocomplete="off"
						maxlength="500"
					/>
				</div>
				<div :class="s.row">
					<div :class="s.field">
						<label :class="s.label" :for="nameId">Name</label>
						<input
							:id="nameId"
							v-model="name"
							:class="s.input"
							type="text"
							name="name"
							autocomplete="name"
							required
							maxlength="200"
							:aria-invalid="fieldErrors.name ? 'true' : undefined"
							:aria-describedby="fieldErrors.name ? nameErrorId : undefined"
						/>
						<p v-if="fieldErrors.name" :id="nameErrorId" :class="s.fieldError">{{ fieldErrors.name }}</p>
					</div>
					<div :class="s.field">
						<label :class="s.label" :for="emailId">Work email</label>
						<input
							:id="emailId"
							v-model="email"
							:class="s.input"
							type="email"
							maxlength="254"
							name="email"
							autocomplete="email"
							required
							:aria-invalid="fieldErrors.email ? 'true' : undefined"
							:aria-describedby="fieldErrors.email ? emailErrorId : undefined"
						/>
						<p v-if="fieldErrors.email" :id="emailErrorId" :class="s.fieldError">{{ fieldErrors.email }}</p>
					</div>
				</div>

				<div :class="s.field">
					<label :class="s.label" :for="companyId">Company</label>
					<input
						:id="companyId"
						v-model="company"
						:class="s.input"
						type="text"
						name="company"
						autocomplete="organization"
						required
						maxlength="1000"
						:aria-invalid="fieldErrors.company ? 'true' : undefined"
						:aria-describedby="fieldErrors.company ? companyErrorId : undefined"
					/>
					<p v-if="fieldErrors.company" :id="companyErrorId" :class="s.fieldError">{{ fieldErrors.company }}</p>
				</div>

				<div :class="s.field">
					<label :class="s.label" :for="pathId">What are you interested in?</label>
					<select
						:id="pathId"
						v-model="path"
						:class="s.input"
						name="path"
						required
						:aria-invalid="fieldErrors.path ? 'true' : undefined"
						:aria-describedby="fieldErrors.path ? pathErrorId : undefined"
					>
						<option v-for="option in applicationPaths" :key="option" :value="option">{{ applicationPathLabels[option] }}</option>
					</select>
					<p v-if="fieldErrors.path" :id="pathErrorId" :class="s.fieldError">{{ fieldErrors.path }}</p>
				</div>

				<div :class="s.field">
					<label :class="s.label" :for="messageId">Message</label>
					<textarea
						:id="messageId"
						v-model="message"
						:class="[s.input, s.textarea]"
						name="message"
						rows="4"
						required
						maxlength="5000"
						:aria-invalid="fieldErrors.message ? 'true' : undefined"
						:aria-describedby="fieldErrors.message ? messageErrorId : undefined"
					/>
					<p v-if="fieldErrors.message" :id="messageErrorId" :class="s.fieldError">{{ fieldErrors.message }}</p>
				</div>

				<div v-if="turnstileSiteKey" ref="turnstileElement" :class="s.field" data-testid="turnstile"></div>
				<input v-if="turnstileSiteKey" type="hidden" name="cf-turnstile-response" :value="turnstileToken" />

				<button type="submit" :class="button({ fullWidth: true })" :disabled="loading">
					{{ loading ? "Sending enquiry..." : "Send enquiry" }}
				</button>
			</fieldset>
			<p v-if="!ready" :class="s.copy">You can <a href="mailto:david@rawkode.academy">email me directly</a> instead.</p>
		</form>
	</div>
</template>

<script setup lang="ts">
import { actions, isInputError } from "astro:actions";
import { academyForms, button } from "@rawkodeacademy/design-system";
import {
	computed,
	nextTick,
	onBeforeUnmount,
	onMounted,
	ref,
	useId,
} from "vue";
import { track } from "@/lib/analytics/track";
import {
	type ApplicationPath,
	applicationPathLabels,
	applicationPaths,
	resolveApplicationPath,
} from "@/lib/partnerships";

const props = withDefaults(
	defineProps<{
		initialPath?: ApplicationPath;
		submittedValues?: {
			name?: string;
			email?: string;
			company?: string;
			path?: string;
			message?: string;
		};
		serverFieldErrors?: Record<string, string>;
		// Public Turnstile site key. Without it the widget is not drawn and the
		// server rejects the enquiry, so the visitor gets the email fallback.
		turnstileSiteKey?: string | undefined;
	}>(),
	{
		initialPath: "Partnership",
		submittedValues: () => ({}),
		serverFieldErrors: () => ({}),
		turnstileSiteKey: undefined,
	},
);

const s = academyForms();
const errorId = `${useId()}-error`;
const honeypotId = `${useId()}-website`;
const nameId = useId();
const emailId = useId();
const companyId = useId();
const pathId = useId();
const messageId = useId();
const nameErrorId = `${nameId}-error`;
const emailErrorId = `${emailId}-error`;
const companyErrorId = `${companyId}-error`;
const pathErrorId = `${pathId}-error`;
const messageErrorId = `${messageId}-error`;

const FALLBACK_ERROR =
	"Your enquiry wasn't sent. Please email me at david@rawkode.academy.";

const isApplicationPath = (value: string): value is ApplicationPath =>
	(applicationPaths as readonly string[]).includes(value);

const submittedText = (value: string | undefined) => value ?? "";
const name = ref(submittedText(props.submittedValues.name));
const email = ref(submittedText(props.submittedValues.email));
const company = ref(submittedText(props.submittedValues.company));
const submittedPath = props.submittedValues.path ?? "";
const path = ref<ApplicationPath>(
	resolveApplicationPath(submittedPath) ?? props.initialPath,
);
const message = ref(submittedText(props.submittedValues.message));
const website = ref("");

const ready = ref(false);
const loading = ref(false);
const submitted = ref(false);
const formStarted = ref(false);
const fallback = ref(false);
const error = ref("");
const errorCode = ref("");
const fieldErrors = ref<Record<string, string>>({
	...props.serverFieldErrors,
});
const fallbackMailto = computed(() => {
	const subject = encodeURIComponent(`Rawkode Academy enquiry: ${applicationPathLabels[path.value]}`);
	const body = encodeURIComponent(
		[
			`Name: ${name.value}`,
			`Email: ${email.value}`,
			`Company: ${company.value}`,
			`Help requested: ${path.value}`,
			"",
			message.value,
		].join("\n"),
	);
	return `mailto:david@rawkode.academy?subject=${subject}&body=${body}`;
});
const statusMessage = computed(() => {
	if (!ready.value) return "Loading enquiry form...";
	if (submitted.value)
		return "Enquiry received. I read every enquiry and will reply by email.";
	return loading.value ? "Sending enquiry..." : "";
});

const formElement = ref<HTMLFormElement | null>(null);
const turnstileElement = ref<HTMLElement | null>(null);
const turnstileToken = ref("");
let turnstileWidgetId: string | undefined;

type TurnstileApi = {
	render: (
		element: HTMLElement,
		options: Record<string, unknown>,
	) => string;
	reset: (widgetId?: string) => void;
	remove: (widgetId?: string) => void;
};
const TURNSTILE_SCRIPT =
	"https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit";
const turnstileApi = () =>
	(window as unknown as { turnstile?: TurnstileApi }).turnstile;

const loadTurnstile = () =>
	new Promise<TurnstileApi>((resolve, reject) => {
		const existing = turnstileApi();
		if (existing) return resolve(existing);
		const script = document.createElement("script");
		script.src = TURNSTILE_SCRIPT;
		script.async = true;
		script.onload = () => {
			const api = turnstileApi();
			if (api) resolve(api);
			else reject(new Error("Turnstile did not load"));
		};
		script.onerror = () => reject(new Error("Turnstile did not load"));
		document.head.append(script);
	});

const mountTurnstile = async () => {
	if (!props.turnstileSiteKey) return;
	await nextTick();
	const element = turnstileElement.value;
	if (!element) return;
	try {
		const api = await loadTurnstile();
		turnstileWidgetId = api.render(element, {
			sitekey: props.turnstileSiteKey,
			callback: (token: string) => {
				turnstileToken.value = token;
			},
			"expired-callback": () => {
				turnstileToken.value = "";
			},
			"error-callback": () => {
				turnstileToken.value = "";
			},
		});
	} catch {
		// The widget could not load: submitting reports it and offers email.
	}
};

const resetTurnstile = () => {
	turnstileToken.value = "";
	if (turnstileWidgetId !== undefined) turnstileApi()?.reset(turnstileWidgetId);
};
const successHeading = ref<HTMLHeadingElement | null>(null);

// The form is replaced on success and the submit button keeps focus on
// errors, so move focus to where the result is.
const focusResult = async () => {
	await nextTick();
	if (submitted.value) {
		successHeading.value?.focus();
		return;
	}
	formElement.value
		?.querySelector<HTMLElement>("[aria-invalid='true']")
		?.focus();
};

const onDocumentClick = (event: MouseEvent) => {
	const target = event.target as HTMLElement | null;
	const trigger = target?.closest<HTMLElement>("[data-apply-path]");
	const value = trigger?.dataset.applyPath;
	if (value && isApplicationPath(value)) {
		path.value = value;
	}
};

onMounted(() => {
	ready.value = true;
	const route = resolveApplicationPath(
		new URLSearchParams(window.location.search).get("route"),
	);
	if (route) {
		path.value = route;
	}
	document.addEventListener("click", onDocumentClick);
	void mountTurnstile();
});

onBeforeUnmount(() => {
	document.removeEventListener("click", onDocumentClick);
	if (turnstileWidgetId !== undefined) {
		turnstileApi()?.remove(turnstileWidgetId);
	}
});

const capturePartnershipEvent = (
	event: "enquiry_form_started" | "enquiry_form_submitted",
) => {
	track(event, {
		form: "partnership_enquiry",
		path: window.location.pathname,
		route: path.value,
		...(event === "enquiry_form_submitted"
			? {
					offer:
						path.value === "Not sure yet"
							? null
							: applicationPathLabels[path.value],
				}
			: {}),
	});
};

const trackStarted = (event: Event) => {
	const target = event.target;
	if (
		formStarted.value ||
		!(
			target instanceof HTMLInputElement ||
			target instanceof HTMLTextAreaElement
		) ||
		!target.matches(
			"input:not([type='hidden']):not([name='website']), textarea",
		) ||
		target.value.length === 0
	) {
		return;
	}
	formStarted.value = true;
	capturePartnershipEvent("enquiry_form_started");
};

const onSubmit = (event: Event) => {
	if (!ready.value) return;
	event.preventDefault();
	if (loading.value) return;
	void submit();
};

async function submit() {
	if (!ready.value || loading.value) return;
	error.value = "";
	errorCode.value = "";
	fieldErrors.value = {};
	fallback.value = false;

	if (props.turnstileSiteKey && !turnstileToken.value) {
		error.value =
			"Please complete the verification, or email me directly if it doesn't load.";
		fallback.value = true;
		void focusResult();
		return;
	}
	loading.value = true;

	try {
		const result = await actions.partnership.apply({
			name: name.value,
			email: email.value,
			company: company.value,
			path: path.value,
			message: message.value,
			website: website.value,
			...(turnstileToken.value
				? { "cf-turnstile-response": turnstileToken.value }
				: {}),
		});

		if (result.error) {
			if (isInputError(result.error)) {
				fieldErrors.value = Object.fromEntries(
					Object.entries(result.error.fields).map(([field, messages]) => [
						field,
						messages?.[0] ?? "Please check this field",
					]),
				);
				error.value = "Please check the highlighted fields.";
			} else {
				error.value = result.error.message || FALLBACK_ERROR;
			}
		} else if (result.data?.success) {
			submitted.value = true;
			if (result.data.accepted !== false) {
				capturePartnershipEvent("enquiry_form_submitted");
			}
		} else if (result.data?.verificationFailed) {
			resetTurnstile();
			error.value =
				"We couldn't verify that you're not a bot. Please try again.";
		} else if (result.data?.rateLimited) {
			error.value =
				"Too many enquiries were sent recently. Please wait a minute and try again.";
		} else {
			fallback.value = true;
			errorCode.value =
				result.data &&
				"code" in result.data &&
				typeof result.data.code === "string"
					? result.data.code
					: "";
			error.value =
				"Something went wrong, so your enquiry wasn't sent. Please email me directly.";
		}
	} catch {
		fallback.value = true;
		error.value = FALLBACK_ERROR;
	} finally {
		// A token is single use, so a failed attempt needs a fresh one.
		if (!submitted.value) resetTurnstile();
		loading.value = false;
		void focusResult();
	}
}
</script>

<style scoped>
.form-controls {
	margin: 0;
	padding: 0;
	border: 0;
	min-inline-size: 0;
}

.form-honeypot {
	position: absolute;
	inset-inline-start: -100vw;
	inline-size: 1px;
	block-size: 1px;
	overflow: hidden;
}
</style>
