interface Window {
	grafanaFaro?: {
		api: {
			pushEvent: (event: string, attributes?: Record<string, unknown>) => void;
			pushError: (error: Error, context?: Record<string, unknown>) => void;
			setSession: (session: { attributes?: Record<string, unknown> }) => void;
		};
	} | null;
}
