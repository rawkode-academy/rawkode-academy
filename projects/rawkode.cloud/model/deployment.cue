package cloud

// One opt-in for the entire production graph. Supply only public inventory.
// No paid requests or disk permissions are enabled by the checked-in file.
deployment: close({production?: #Production})

#Production: {
	buy!:                 "three-EM-A610R-NVMe-fr-par-1-monthly"
	organizationID!:      #ID
	offerID:              #ID
	optionID:             #ID
	optionMode!:          "paid" | "included"
	commitment!:          "one_month"
	maxMonthlyCents!:     int & >0 & <=99999999
	maxSetupCents!:       int & >=0 & <=99999999
	clusterCA:            string & =~"^[0-9a-f]{64}$"
	platformDigest:       string & =~"^[0-9a-f]{64}$"
	credentialGeneration: int & >=1
	isolation!:           "external-acl-confirmed"
	bootstrap!:           "initialize-empty-quorum"
	sources:              {gateway: string, recovery: string}
	gatewaySSHKey:        string & =~"^SHA256:[A-Za-z0-9+/]{43}$"
}
