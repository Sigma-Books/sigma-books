<script lang="ts">
	import { invalidateAll } from '$app/navigation';
	import AdresseInvalide from '#lib/composants/AdresseInvalide.svelte';
	import MessageErreur from '#lib/composants/MessageErreur.svelte';
	import NavigationDossier from '#lib/composants/NavigationDossier.svelte';
	import FicheCompteTresorerie from '#lib/composants/tresorerie/FicheCompteTresorerie.svelte';
	import FormulaireCompteTresorerie from '#lib/composants/tresorerie/FormulaireCompteTresorerie.svelte';
	import ListeComptesTresorerie from '#lib/composants/tresorerie/ListeComptesTresorerie.svelte';
	import VirementsInternes from '#lib/composants/tresorerie/VirementsInternes.svelte';
	import { ROLES_SAISIE, ROLES_TRESORERIE_PARAMETRAGE } from '#lib/contexte-dossier.ts';
	import '#lib/styles/editions.css';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	const relire = () => invalidateAll();
</script>

<svelte:head>
	<title>Trésorerie — Sigma Books</title>
</svelte:head>

{#if data.contenu === null}
	<AdresseInvalide />
{:else if !data.contenu.ok}
	<h1>Trésorerie</h1>
	<MessageErreur erreur={data.contenu.erreur} contexte="La trésorerie n’a pas pu être chargée." />
{:else}
	{@const { contexte, valeur } = data.contenu.valeur}
	<h1>Trésorerie — {contexte.nomDossier.nom}</h1>
	<NavigationDossier
		cabinet={contexte.cabinet}
		dossier={contexte.dossier}
		actif="tresorerie"
		role={contexte.membre.role}
	/>

	<section aria-labelledby="titre-comptes-treso">
		<h2 id="titre-comptes-treso">Comptes de trésorerie</h2>
		<p class="aide">
			Soldes et avertissements sont calculés par le serveur sur les écritures validées. Un
			avertissement (caisse ou portefeuille créditeur, plafond dépassé) n’empêche jamais une
			écriture.
		</p>
		<ListeComptesTresorerie
			cabinet={contexte.cabinet}
			dossier={contexte.dossier}
			comptes={valeur.comptes}
			regional={contexte.regional}
			choisi={valeur.choisi}
		/>
	</section>

	{#if valeur.choisi !== null && valeur.fiche === null}
		<div class="message message-erreur" role="alert">
			<p>Ce compte de trésorerie est introuvable dans ce dossier.</p>
		</div>
	{/if}
	{#if valeur.fiche !== null}
		{#if valeur.arretes !== null && !valeur.arretes.ok}
			<MessageErreur
				erreur={valeur.arretes.erreur}
				contexte="Les arrêtés de caisse n’ont pas pu être lus."
			/>
		{/if}
		{#key `${contexte.dossier}/${valeur.fiche.id}/${valeur.fiche.solde}/${valeur.fiche.archive}`}
			<FicheCompteTresorerie
				cabinet={contexte.cabinet}
				dossier={contexte.dossier}
				compte={valeur.fiche}
				plan={valeur.plan}
				arretes={valeur.arretes?.ok ? valeur.arretes.valeur : []}
				regional={contexte.regional}
				peutParametrer={ROLES_TRESORERIE_PARAMETRAGE.includes(contexte.membre.role)}
				peutArreter={ROLES_SAISIE.includes(contexte.membre.role)}
				onmaj={relire}
			/>
		{/key}
	{/if}

	{#if ROLES_TRESORERIE_PARAMETRAGE.includes(contexte.membre.role)}
		<FormulaireCompteTresorerie
			cabinet={contexte.cabinet}
			dossier={contexte.dossier}
			regional={contexte.regional}
			oncree={relire}
		/>
	{/if}

	<VirementsInternes virements={valeur.virements} regional={contexte.regional} />
{/if}
